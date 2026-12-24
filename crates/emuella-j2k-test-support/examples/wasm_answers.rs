//! Write the facade's native answers that the WebAssembly package repeats.
//!
//! The one argument is a directory that the example `python_binding_fixtures`
//! has filled. Its `manifest.json` already holds full answers for some
//! streams. This program adds `wasm.json` for the breadth: every stream and
//! file there, those that the encoder's cases made included, decoded whole, in
//! part and rendered, and damaged copies of a few of them. An answer is the
//! image's size and colour model, each component's format and size, and a hash
//! of the samples, or the refusal. It also writes two larger images, on which
//! the package's memory is measured, and more encodes with regions of interest
//! than the Python binding's cases have. One more file has colour code points.
//! `part2.json` has the encodes with extensions of Part 2 that all adapters
//! repeat.
//! `movies.json` has the answers for Motion JPEG 2000 files, which
//! `support/movie_answers.rs` describes.

#[path = "support/icc_profile.rs"]
mod icc_profile;
#[path = "support/movie_answers.rs"]
mod movie_answers;
#[path = "support/movies.rs"]
mod movies;

use std::path::{Path, PathBuf};

use emuella_j2k::{
    ColorCodePoints, ColorModel, DecodeLimits, DecodeOptions, FileColor, FileFormat,
    FileWriteOptions, GeneralEncodeBlockCoder, GeneralEncodeComponent, GeneralEncodeControl,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePart2, GeneralEncodeRegion, Image, ImageData, J2kError,
    PartialDecodeOptions, Region, ResolutionLevel, Result, UnsupportedFeature, decode,
    decode_partial, decode_rendered_partial, encode_general_file, encode_general_with,
    general_encode_decorrelation, inspect,
};
use emuella_j2k_test_support::part2;
use serde_json::{Value, json};

/// The limit of every request here, which keeps damaged sizes small too.
const MAX_OUTPUT_SAMPLES: u64 = 1 << 22;

fn main() {
    let directory = PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    let mut files = Vec::new();
    for fixture in read(&directory, "manifest.json")["fixtures"]
        .as_array()
        .unwrap()
    {
        files.push(file_name(&fixture["file"]));
    }
    for case in read(&directory, "encode.json")["cases"].as_array().unwrap() {
        if case["result"]["file"].is_string() {
            files.push(file_name(&case["result"]["file"]));
        }
    }
    files.push(code_points(&directory));
    let streams: Vec<Value> = files.iter().map(|file| answers(&directory, file)).collect();
    let damaged: Vec<Value> = [
        "general-part1.j2k",
        "general-ht.j2k",
        "container-palette.jp2",
        "container-jph.jph",
    ]
    .iter()
    .map(|file| damaged(&directory, file))
    .collect();
    let large = large(&directory);
    let regions = regions(&directory);
    std::fs::write(
        directory.join("wasm.json"),
        serde_json::to_string(&json!({
            "maxOutputSamples": MAX_OUTPUT_SAMPLES,
            "streams": streams,
            "damaged": damaged,
            "large": large,
            "regions": regions,
        }))
        .unwrap(),
    )
    .unwrap();
    part2_answers(&directory);
    movie_answers::write(&directory);
}

/// The shared encodes with extensions of Part 2, in `part2.json` with files of
/// the codestreams and of the planes of the pictures.
fn part2_answers(directory: &Path) {
    let within = directory.join("part2");
    std::fs::create_dir_all(&within).unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(within.join(name), bytes).unwrap();
    for picture in [
        part2::Picture::Color,
        part2::Picture::Grey,
        part2::Picture::Signed,
    ] {
        write(picture.name(), &picture.planes().concat());
    }
    let cases = part2::encoded().into_iter().chain(part2::refused());
    let cases: Vec<Value> = cases
        .enumerate()
        .map(|(index, case)| {
            let result = match case.result {
                Ok(bytes) => {
                    let file = format!("part2/{index}.j2k");
                    std::fs::write(directory.join(&file), &bytes).unwrap();
                    let options = PartialDecodeOptions::default().with_limits(limits());
                    json!({"file": file, "answer": answer(decode_partial(&bytes, &options))})
                }
                Err(error) => json!({"message": error.to_string()}),
            };
            json!({"name": case.name, "picture": case.picture.name(), "result": result})
        })
        .collect();
    std::fs::write(
        directory.join("part2.json"),
        serde_json::to_string(&json!({
            "width": part2::WIDTH,
            "height": part2::HEIGHT,
            "cases": cases,
            "decorrelation": decorrelation(),
        }))
        .unwrap(),
    )
    .unwrap();
}

/// The arrays that keep one and two components of the picture in colour.
fn decorrelation() -> Vec<Value> {
    let planes = part2::Picture::Color.planes();
    let components: Vec<_> = planes
        .iter()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, part2::WIDTH))
        .collect();
    let (width, height) = (part2::WIDTH as u32, part2::HEIGHT as u32);
    let image = GeneralEncodeImage::new(width, height, &components);
    [1_usize, 2]
        .map(|kept| {
            let found = general_encode_decorrelation(
                &image,
                &GeneralEncodePart2::default(),
                &[2, 0, 1],
                kept,
                &GeneralEncodeControl::default(),
            )
            .unwrap();
            let floats = |values: &[f32]| {
                let values: Vec<_> = values.iter().map(|one| f64::from(*one)).collect();
                json!({"kind": "float_32", "values": values})
            };
            json!({
                "kept": kept,
                "array": floats(&found.array),
                "offsets": floats(&found.offsets),
                "variances": found.variances,
            })
        })
        .to_vec()
}

fn read(directory: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(directory.join(name)).unwrap()).unwrap()
}

fn file_name(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// The answers for one stream: whole, at half size, a window, and rendered
/// whole and in part.
fn answers(directory: &Path, file: &str) -> Value {
    let bytes = std::fs::read(directory.join(file)).unwrap();
    let limits = limits();
    let window = Region {
        x: 1,
        y: 2,
        width: 9,
        height: 5,
    };
    let partial = PartialDecodeOptions::default().with_limits(limits);
    let half = partial
        .clone()
        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
    let windowed = partial.clone().with_region(Some(window));
    let rendered = DecodeOptions::default().with_limits(limits);
    let window = json!({"x": 1, "y": 2, "width": 9, "height": 5});
    json!({
        "file": file,
        "cases": [
            {"options": {}, "answer": answer(decode_partial(&bytes, &partial))},
            {"options": {"reduce": 1}, "answer": answer(decode_partial(&bytes, &half))},
            {
                "options": {"region": window},
                "answer": answer(decode_partial(&bytes, &windowed)),
            },
            {
                "options": {"mode": "rendered"},
                "answer": answer(decode(&bytes, &rendered)),
            },
            {
                "options": {"mode": "rendered", "reduce": 1},
                "answer": answer(decode_rendered_partial(&bytes, &half)),
            },
            {
                "options": {"mode": "rendered", "region": window},
                "answer": answer(decode_rendered_partial(&bytes, &windowed)),
            },
        ],
    })
}

fn limits() -> DecodeLimits {
    DecodeLimits::default()
        .with_max_threads(1)
        .with_max_output_samples(MAX_OUTPUT_SAMPLES)
}

/// Copies of one stream cut short, and with one byte changed.
fn damaged(directory: &Path, file: &str) -> Value {
    let whole = std::fs::read(directory.join(file)).unwrap();
    let mut cases = Vec::new();
    for part in 0..24 {
        let length = whole.len() * part / 24;
        cases.push(json!({"length": length, "answer": inspected(&whole[..length])}));
    }
    // A linear congruential sequence chooses the bytes and their values.
    let mut state = 0x2545_f491_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    for _ in 0..160 {
        let offset = next() % whole.len();
        let value = whole[offset] ^ (1 + next() % 255) as u8;
        let mut bytes = whole.clone();
        bytes[offset] = value;
        cases.push(json!({"offset": offset, "value": value, "answer": inspected(&bytes)}));
    }
    json!({"file": file, "cases": cases})
}

/// What the package does with bytes: it inspects them, then decodes.
fn inspected(bytes: &[u8]) -> Value {
    if let Err(error) = inspect(bytes, &Default::default()) {
        return refusal(&error);
    }
    let partial = PartialDecodeOptions::default().with_limits(limits());
    answer(decode_partial(bytes, &partial))
}

fn answer(result: Result<Image>) -> Value {
    let image = match result {
        Ok(image) => image,
        Err(error) => return refusal(&error),
    };
    let ImageData::Planes(planes) = &image.data else {
        panic!("the facade's output is not in planes");
    };
    let mut hash = 0x811c_9dc5_u32;
    for (plane, info) in planes.iter().zip(&image.component_info) {
        let size = info.sample_format.bytes_per_sample();
        for sample in plane.chunks_exact(size) {
            let extension = if info.sample_format.signed && sample[size - 1] >= 0x80 {
                0xff
            } else {
                0
            };
            let mut word = [extension; 4];
            word[..size].copy_from_slice(sample);
            hash = (hash ^ u32::from_le_bytes(word)).wrapping_mul(0x0100_0193);
        }
    }
    json!({
        "width": image.info.width,
        "height": image.info.height,
        "colorModel": color_model(image.info.color_model),
        "components": image
            .component_info
            .iter()
            .map(|info| {
                let format = info.sample_format;
                json!([format.bits_per_sample, format.signed, info.width, info.height])
            })
            .collect::<Vec<_>>(),
        "hash": hash,
    })
}

fn color_model(model: ColorModel) -> &'static str {
    match model {
        ColorModel::Grayscale => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Rgba => "rgba",
        ColorModel::RgbaPremultiplied => "rgba_premultiplied",
        ColorModel::Unknown => "unknown",
        model => panic!("no name for {model:?}"),
    }
}

fn refusal(error: &J2kError) -> Value {
    let (name, feature) = match error {
        J2kError::InvalidParameter { .. } => ("InvalidArgumentError", None),
        J2kError::InvalidInput { .. } | J2kError::TruncatedInput { .. } => {
            ("InvalidInputError", None)
        }
        J2kError::Unsupported { feature, .. } => ("UnsupportedError", Some(feature_name(*feature))),
        J2kError::LimitExceeded { .. } => ("ResourceLimitError", None),
        error => panic!("no name for {error}"),
    };
    json!({"error": name, "feature": feature, "message": error.to_string()})
}

fn feature_name(feature: UnsupportedFeature) -> &'static str {
    match feature {
        UnsupportedFeature::InputFormat => "input_format",
        UnsupportedFeature::ContainerBox => "container_box",
        UnsupportedFeature::MarkerSegment => "marker_segment",
        UnsupportedFeature::ProgressionOrder => "progression_order",
        UnsupportedFeature::WaveletTransform => "wavelet_transform",
        UnsupportedFeature::EntropyCoder => "entropy_coder",
        UnsupportedFeature::ColorModel => "color_model",
        UnsupportedFeature::ComponentLayout => "component_layout",
        UnsupportedFeature::PartialDecodeMode => "partial_decode_mode",
        feature => panic!("no name for {feature:?}"),
    }
}

/// A JPH file whose colour is given by code points that rendering converts.
fn code_points(directory: &Path) -> String {
    let (width, height) = (21_u32, 13_u32);
    let planes = [3_u32, 5, 11].map(|step| {
        (0..width * height)
            .map(|index| (40 + index * step % 170) as u8)
            .collect::<Vec<_>>()
    });
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, width as usize));
    let bytes = encode_general_file(
        &GeneralEncodeImage::new(width, height, &components),
        &GeneralEncodeOptions::default().with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        )),
        &GeneralEncodeMarkers::default(),
        &GeneralEncodeControl::default(),
        &FileWriteOptions::new(
            FileFormat::Jph,
            FileColor::CodePoints(ColorCodePoints::new(12, 4, 6, false)),
        ),
    )
    .unwrap();
    let rendered = decode(&bytes, &DecodeOptions::default()).unwrap();
    assert_eq!(rendered.info.color_model, ColorModel::Rgb);
    let file = "code-points.jph".to_owned();
    std::fs::write(directory.join(&file), bytes).unwrap();
    file
}

/// Two images of 640 by 480 pixels, in JP2 and JPH files.
fn large(directory: &Path) -> Value {
    let (width, height) = (640_u32, 480_u32);
    let planes = [1_u32, 2, 3].map(|seed| {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| ((x * seed + y * 2) / 5 + (x * y) % 7) as u8))
            .collect::<Vec<_>>()
    });
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, width as usize));
    let options = GeneralEncodeOptions::default().with_component_transform(true);
    let mut files = Vec::new();
    for (name, format, options) in [
        ("large.jp2", FileFormat::Jp2, options),
        (
            "large.jph",
            FileFormat::Jph,
            options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            )),
        ),
    ] {
        let bytes = encode_general_file(
            &GeneralEncodeImage::new(width, height, &components),
            &options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            &FileWriteOptions::new(format, FileColor::Srgb),
        )
        .unwrap();
        std::fs::write(directory.join(name), &bytes).unwrap();
        files.push(json!({"file": name, "answer": inspected(&bytes)}));
    }
    Value::Array(files)
}

/// One image of three components, encoded with a region of interest in each.
fn regions(directory: &Path) -> Value {
    let (width, height) = (48_u32, 37_u32);
    let samples: Vec<u8> = (0..3 * width * height)
        .map(|index| ((index * 5) % 251 + index % 4) as u8)
        .collect();
    let mask: Vec<u8> = (0..width * height)
        .map(|index| u8::from(index % 11 == 0 && index % width > 20) * 9)
        .collect();
    std::fs::write(directory.join("region-samples.bin"), &samples).unwrap();
    std::fs::write(directory.join("region-mask.bin"), &mask).unwrap();
    let rectangle = |x, y, width, height| {
        (
            GeneralEncodeRegion::Rectangle {
                x,
                y,
                width,
                height,
            },
            json!({"x": x, "y": y, "width": width, "height": height}),
        )
    };
    let masked = |samples, name| {
        (
            GeneralEncodeRegion::Mask {
                samples,
                stride_bytes: width as usize,
            },
            json!({"mask": name}),
        )
    };
    let nothing = vec![0; mask.len()];
    std::fs::write(directory.join("region-nothing.bin"), &nothing).unwrap();
    let ht = GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement);
    let cases = [
        ("rectangle", rectangle(7, 5, 20, 13), Default::default()),
        ("one sample", rectangle(47, 36, 1, 1), ht),
        ("mask", masked(&mask, "region-mask.bin"), Default::default()),
        ("ht mask", masked(&mask, "region-mask.bin"), ht),
        ("no sample", masked(&nothing, "region-nothing.bin"), ht),
        ("empty", rectangle(3, 3, 0, 4), Default::default()),
        ("outside", rectangle(40, 0, 9, 9), Default::default()),
    ];
    let plane = (width * height) as usize;
    let cases = cases.map(|(name, (region, described), coder)| {
        let components: Vec<_> = samples
            .chunks_exact(plane)
            .map(|samples| {
                GeneralEncodeComponent::new(8, false, samples, width as usize).with_region(region)
            })
            .collect();
        let encoded = encode_general_with(
            &GeneralEncodeImage::new(width, height, &components),
            &GeneralEncodeOptions::default()
                .with_component_transform(true)
                .with_block_coder(coder),
            &GeneralEncodeMarkers::default()
                .with_quality_layers(GeneralEncodeLayers::Bytes(&[2500, u64::MAX])),
            &GeneralEncodeControl::default(),
        );
        let answer = match encoded {
            Ok(bytes) => {
                let file = format!("region-{}.j2k", name.replace(' ', "-"));
                std::fs::write(directory.join(&file), bytes).unwrap();
                json!({"file": file})
            }
            Err(error) => refusal(&error),
        };
        json!({
            "name": name,
            "region": described,
            "blockCoder": if coder == ht { "high_throughput" } else { "classic" },
            "htPasses": (coder == ht).then_some("refinement"),
            "answer": answer,
        })
    });
    json!({
        "width": width,
        "height": height,
        "samples": "region-samples.bin",
        "cases": cases,
    })
}
