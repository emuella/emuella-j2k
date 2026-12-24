//! The encodes that the Python binding's tests repeat, with the facade's
//! answers.
//!
//! `encode.json` lists cases. Each has the arguments of the Python call, where
//! an object with `samples` stands for an array and one with `file` for the
//! bytes of a file, and the facade's answer to the same request: what it needs
//! and the bytes it returns, or its refusal. Every image is made here from
//! arithmetic. The facade reads packed little-endian samples; the array of the
//! Python call may have wider items, another byte order or interleaved
//! components. The region of a component is a rectangle or such an array.

use std::path::{Path, PathBuf};

use emuella_j2k::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FileColor,
    FileFormat, FileImageHeader, FileMetadata, FilePalette, FileWriteOptions,
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeFrameRate,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeTileParts,
    GeneralEncodeTileProgression, GeneralEncodeVolume, GridResolution, J2kError, ProgressionOrder,
    ResolutionInfo, SampleFormat, encode_general_file, encode_general_with,
    general_encode_requirements, wrap_codestream,
};
use serde_json::{Value, json};

use super::icc_profile;

/// One component's samples: a ramp with a wave of a period that differs
/// between components.
struct Plane {
    width: usize,
    height: usize,
    bits: u8,
    signed: bool,
    values: Vec<i64>,
    /// The samples as the facade takes them.
    packed: Vec<u8>,
}

impl Plane {
    fn new(width: usize, height: usize, bits: u8, signed: bool, seed: usize) -> Self {
        let range = 1_i64 << bits;
        let lowest = if signed { -range / 2 } else { 0 };
        let values = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| {
                let ramp = (x * (seed + 3) + y * 5) as i64 * range / 256;
                let wave = ((x * x + y * (seed + 7)) % 23) as i64 * range / 64;
                lowest + (ramp + wave).rem_euclid(range)
            })
            .collect();
        Self::of(width, height, bits, signed, values)
    }

    fn of(width: usize, height: usize, bits: u8, signed: bool, values: Vec<i64>) -> Self {
        let packed = items(&values, usize::from(bits.div_ceil(8)), false);
        Self {
            width,
            height,
            bits,
            signed,
            values,
            packed,
        }
    }

    fn component(&self) -> GeneralEncodeComponent<'_> {
        GeneralEncodeComponent::new(
            self.bits,
            self.signed,
            &self.packed,
            self.width * usize::from(self.bits.div_ceil(8)),
        )
    }
}

/// Integers in two's complement, `bytes` each.
fn items(values: &[i64], bytes: usize, big_endian: bool) -> Vec<u8> {
    let mut items = Vec::new();
    for value in values {
        let mut item = value.to_le_bytes()[..bytes].to_vec();
        if big_endian {
            item.reverse();
        }
        items.extend(item);
    }
    items
}

struct Cases {
    destination: PathBuf,
    cases: Vec<Value>,
    files: usize,
}

/// A request in the facade's terms.
struct Request<'a> {
    image: GeneralEncodeImage<'a>,
    options: GeneralEncodeOptions,
    markers: GeneralEncodeMarkers<'a>,
    control: GeneralEncodeControl<'a>,
    file: Option<FileWriteOptions<'a>>,
}

impl<'a> Request<'a> {
    fn new(width: u32, height: u32, components: &'a [GeneralEncodeComponent<'a>]) -> Self {
        Self {
            image: GeneralEncodeImage::new(width, height, components),
            options: GeneralEncodeOptions::default(),
            markers: GeneralEncodeMarkers::default(),
            control: GeneralEncodeControl::default(),
            file: None,
        }
    }

    fn options(mut self, options: GeneralEncodeOptions) -> Self {
        self.options = options;
        self
    }

    fn markers(mut self, markers: GeneralEncodeMarkers<'a>) -> Self {
        self.markers = markers;
        self
    }

    fn control(mut self, control: GeneralEncodeControl<'a>) -> Self {
        self.control = control;
        self
    }

    fn file(mut self, file: FileWriteOptions<'a>) -> Self {
        self.file = Some(file);
        self
    }
}

impl Cases {
    fn write(&mut self, bytes: &[u8]) -> Value {
        self.files += 1;
        let name = format!("encode-{}.bin", self.files);
        std::fs::write(self.destination.join(&name), bytes).unwrap();
        json!({"file": name})
    }

    /// An array of `format`, a type of the `struct` module, whose items have
    /// `bytes` bytes.
    fn array(&mut self, format: &str, bytes: usize, shape: &[usize], values: &[i64]) -> Value {
        assert_eq!(shape.iter().product::<usize>(), values.len());
        let samples = self.write(&items(values, bytes, format.starts_with('>')));
        json!({"samples": samples, "format": format, "shape": shape})
    }

    /// The array of a component whose items have the size of its samples.
    fn plane(&mut self, plane: &Plane) -> Value {
        let (format, bytes) = match (plane.bits, plane.signed) {
            (..=8, false) => ("B", 1),
            (..=8, true) => ("b", 1),
            (..=16, false) => ("H", 2),
            (..=16, true) => ("h", 2),
            (_, false) => ("I", 4),
            (_, true) => ("i", 4),
        };
        self.array(format, bytes, &[plane.height, plane.width], &plane.values)
    }

    /// Record a case: `python` has the `image` and any arguments of the
    /// `encoder`, the `call` and the `file`.
    fn add(&mut self, name: &str, python: Value, request: &Request<'_>) -> Option<Vec<u8>> {
        let Request {
            image,
            options,
            markers,
            control,
            file,
        } = request;
        let requirements = match general_encode_requirements(image, options, markers) {
            Ok(needs) => json!({
                "component_samples": needs.component_samples,
                "code_blocks": needs.code_blocks,
                "working_bytes": needs.working_bytes,
            }),
            Err(error) => refusal(&error),
        };
        let result = match file {
            Some(file) => encode_general_file(image, options, markers, control, file),
            None => encode_general_with(image, options, markers, control),
        };
        let mut case = python;
        case["name"] = name.into();
        case["requirements"] = requirements;
        case["profile_bytes"] = json!([
            options.profile.max_frame_bytes(),
            options.profile.max_component_bytes(),
        ]);
        let bytes = result.as_ref().ok().cloned();
        case["result"] = self.answer(result);
        self.cases.push(case);
        bytes
    }

    fn wrap(&mut self, name: &str, file: Value, codestream: &[u8], options: &FileWriteOptions<'_>) {
        let input = self.write(codestream);
        let result = self.answer(wrap_codestream(codestream, options));
        self.cases
            .push(json!({"name": name, "codestream": input, "file": file, "result": result}));
    }

    fn answer(&mut self, result: Result<Vec<u8>, J2kError>) -> Value {
        match result {
            Ok(bytes) => self.write(&bytes),
            Err(error) => refusal(&error),
        }
    }
}

pub fn refusal(error: &J2kError) -> Value {
    let mut refusal = super::refusal(error);
    refusal["error"]["message"] = error.to_string().into();
    refusal["error"]["attributes"] = match error {
        J2kError::SampleOutOfRange { component, x, y } => {
            json!({"component": component, "x": x, "y": y})
        }
        J2kError::LayerTargetTooSmall {
            layer,
            needed,
            target,
        } => json!({"layer": layer, "target": target, "needed": needed, "reached": null}),
        J2kError::LayerTargetTooHigh {
            layer,
            reached,
            target,
        } => json!({"layer": layer, "target": target, "needed": null, "reached": reached}),
        _ => json!({}),
    };
    refusal
}

fn step(exponent: u8, mantissa: u16) -> GeneralEncodeStep {
    GeneralEncodeStep::new(exponent, mantissa).unwrap()
}

/// Values of several planes, sample by sample.
fn interleave(planes: &[Plane]) -> Vec<i64> {
    (0..planes[0].values.len())
        .flat_map(|index| planes.iter().map(move |plane| plane.values[index]))
        .collect()
}

pub fn write(destination: &Path) {
    let mut cases = Cases {
        destination: destination.to_owned(),
        cases: Vec::new(),
        files: 0,
    };
    layouts(&mut cases);
    coding(&mut cases);
    markers(&mut cases);
    layers(&mut cases);
    regions(&mut cases);
    profiles(&mut cases);
    files(&mut cases);
    refusals(&mut cases);
    std::fs::write(
        destination.join("encode.json"),
        serde_json::to_string_pretty(&json!({"cases": cases.cases})).unwrap(),
    )
    .unwrap();
}

/// Every type of item, byte order and arrangement of components.
fn layouts(cases: &mut Cases) {
    let small = GeneralEncodeOptions::default().with_decomposition_levels(2);
    for (name, bits, signed, format, bytes, precision) in [
        ("bool", 1, false, "?", 1, None),
        ("uint8", 8, false, "B", 1, None),
        ("uint8-5", 5, false, "B", 1, Some(5)),
        ("int8", 8, true, "b", 1, None),
        ("uint16", 16, false, "H", 2, None),
        ("uint16-8", 8, false, "H", 2, Some(8)),
        ("uint16-12-big", 12, false, ">H", 2, Some(12)),
        ("int16", 16, true, "h", 2, None),
        ("int16-7", 7, true, "h", 2, Some(7)),
        ("int16-7-big", 7, true, ">h", 2, Some(7)),
        ("uint32-20", 20, false, "I", 4, Some(20)),
        ("int32-24", 24, true, "i", 4, Some(24)),
        ("int32-20-big", 20, true, ">i", 4, Some(20)),
        ("uint32-26-big", 26, false, ">I", 4, Some(26)),
        ("uint64-9", 9, false, "Q", 8, Some(9)),
        ("int64-27", 27, true, "q", 8, Some(27)),
    ] {
        let plane = Plane::new(23, 17, bits, signed, 0);
        let array = cases.array(format, bytes, &[17, 23], &plane.values);
        cases.add(
            name,
            json!({
                "image": array,
                "encoder": {"coding": {"decomposition_levels": 2}},
                "call": {"precision": precision},
            }),
            &Request::new(23, 17, &[plane.component()]).options(small),
        );
    }

    let colour = [0, 1, 2].map(|seed| Plane::new(21, 13, 10, false, seed));
    let components = [0, 1, 2].map(|index: usize| colour[index].component());
    let request = Request::new(21, 13, &components)
        .options(GeneralEncodeOptions::default().with_component_transform(true));
    let interleaved = cases.array("H", 2, &[13, 21, 3], &interleave(&colour));
    let big = cases.array(">I", 4, &[13, 21, 3], &interleave(&colour));
    let planar = cases.array(
        "H",
        2,
        &[3, 13, 21],
        &colour.each_ref().map(|plane| plane.values.clone()).concat(),
    );
    let list = colour.each_ref().map(|plane| cases.plane(plane));
    for (name, image, layout) in [
        ("interleaved", interleaved, "HWC"),
        ("interleaved-big", big, "HWC"),
        ("planar", planar, "CHW"),
        ("list", json!(list), "HWC"),
    ] {
        cases.add(
            name,
            json!({
                "image": image,
                "encoder": {"component_transform": true},
                "call": {"layout": layout, "precision": 10},
            }),
            &request,
        );
    }

    // An image area of 33 by 19 from (5, 3), whose size the first component
    // tells, and components of differing types and samplings.
    let luma = Plane::new(33, 19, 8, false, 0);
    let chroma = Plane::new(16, 9, 12, true, 1);
    let narrow = Plane::new(11, 19, 1, false, 2);
    let components = [
        luma.component(),
        chroma.component().with_separation(2, 2),
        narrow.component().with_separation(3, 1),
    ];
    let mut request = Request::new(33, 19, &components).options(
        GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_tile_size(16, 11)
            .with_tile_origin(2, 1),
    );
    request.image = request.image.with_origin(5, 3);
    let image = json!([
        cases.plane(&luma),
        {"component": cases.plane(&chroma), "precision": 12, "separation": [2, 2]},
        {"component": cases.plane(&narrow), "precision": 1, "separation": [3, 1]},
    ]);
    let encoder = json!({
        "coding": {"decomposition_levels": 3}, "tile_size": [16, 11], "tile_origin": [2, 1],
    });
    cases.add(
        "sampling",
        json!({"image": image, "encoder": encoder, "call": {"origin": [5, 3]}}),
        &request,
    );
    // With no component of the reference grid's own sampling, the caller
    // gives the size.
    let components = [chroma.component().with_separation(2, 2)];
    let mut request = Request::new(33, 19, &components);
    request.image = request.image.with_origin(5, 3);
    let image = json!(
        {"component": cases.plane(&chroma), "precision": 12, "separation": [2, 2]}
    );
    cases.add(
        "size",
        json!({"image": image, "call": {"size": [33, 19], "origin": [5, 3]}}),
        &request,
    );
}

/// Every parameter of the coding of components.
fn coding(cases: &mut Cases) {
    let plane = Plane::new(70, 41, 8, false, 0);
    let other = Plane::new(70, 41, 8, false, 1);
    let array = cases.plane(&plane);
    let defaults = GeneralEncodeOptions::default();
    let style = |styles: &[GeneralEncodeCodeBlockStyle]| {
        styles
            .iter()
            .fold(GeneralEncodeCodeBlockStyle::NONE, |all, style| {
                all.with(*style)
            })
    };
    let mut precincts = defaults.precinct_exponents;
    precincts[..3].copy_from_slice(&[(4, 3), (5, 5), (6, 5)]);
    for (name, python, options) in [
        (
            "styles",
            json!({
                "code_block_size": [16, 32],
                "code_block_style": ["bypass", "reset_contexts", "terminate_each_pass"],
            }),
            defaults
                .with_code_block_exponents(4, 5)
                .with_code_block_style(style(&[
                    GeneralEncodeCodeBlockStyle::BYPASS,
                    GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
                    GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
                ])),
        ),
        (
            "other-styles",
            json!({
                "code_block_style":
                    ["vertically_causal", "predictable_termination", "segmentation_symbols"],
            }),
            defaults.with_code_block_style(style(&[
                GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
                GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
                GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
            ])),
        ),
        (
            "ht",
            json!({"block_coder": "high_throughput"}),
            defaults.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Cleanup,
            )),
        ),
        (
            "ht-refinement",
            json!({"block_coder": "high_throughput", "ht_passes": "refinement"}),
            defaults.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                GeneralEncodeHtPasses::Refinement,
            )),
        ),
        (
            "mixed",
            json!({"block_coder": "mixed", "ht_passes": "cleanup", "code_block_size": [8, 8]}),
            defaults.with_code_block_exponents(3, 3).with_block_coder(
                GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
            ),
        ),
        (
            "precinct",
            json!({"precincts": [[32, 64]]}),
            defaults.with_precinct_exponents([(5, 6); 33]),
        ),
        (
            "precincts",
            json!({"decomposition_levels": 2, "precincts": [[16, 8], [32, 32], [64, 32]]}),
            defaults
                .with_decomposition_levels(2)
                .with_precinct_exponents(precincts),
        ),
        (
            "no-levels",
            json!({"decomposition_levels": 0}),
            defaults.with_decomposition_levels(0),
        ),
    ] {
        cases.add(
            name,
            json!({"image": array, "encoder": {"coding": python}}),
            &Request::new(70, 41, &[plane.component()]).options(options),
        );
    }

    let two_levels = defaults.with_decomposition_levels(2);
    let steps: Vec<_> = (0..7).map(|band| step(10 - band / 3, 100)).collect();
    let steps_json: Vec<_> = steps
        .iter()
        .map(|step| [u16::from(step.exponent()), step.mantissa()])
        .collect();
    let component = plane.component();
    for (name, quantization, guard_bits, described) in [
        (
            "derived",
            json!([9, 512]),
            json!(null),
            component.with_quantization(GeneralEncodeQuantization::ScalarDerived(step(9, 512))),
        ),
        (
            "derived-for-size",
            json!({"size": 0.3, "bits_per_sample": 8, "decomposition_levels": 2}),
            json!(null),
            component.with_quantization(GeneralEncodeQuantization::ScalarDerived(
                GeneralEncodeStep::derived_for_size(0.3, 8, 2).unwrap(),
            )),
        ),
        (
            "expounded",
            json!(steps_json),
            json!(3),
            component
                .with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps))
                .with_guard_bits(3),
        ),
        (
            "guard-bits",
            json!("reversible"),
            json!(4),
            component.with_guard_bits(4),
        ),
    ] {
        cases.add(
            name,
            json!({
                "image": array,
                "encoder": {
                    "coding": {"decomposition_levels": 2},
                    "quantization": quantization,
                    "guard_bits": guard_bits,
                },
            }),
            &Request::new(70, 41, &[described]).options(two_levels),
        );
    }

    // One component that differs from the encoder's coding in every way, and
    // one that follows it.
    let own = GeneralEncodeCoding::default()
        .with_decomposition_levels(1)
        .with_code_block_exponents(4, 4)
        .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
            GeneralEncodeHtPasses::Cleanup,
        ))
        .with_precinct_exponents([(6, 6); 33]);
    let components = [
        plane
            .component()
            .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(9, 0)))
            .with_guard_bits(3),
        other.component().with_guard_bits(2).with_coding(&own),
    ];
    let array = cases.plane(&plane);
    let other = cases.plane(&other);
    cases.add(
        "own-coding",
        json!({
            "image": [array, {
                "component": other,
                "quantization": "reversible",
                "guard_bits": 2,
                "coding": {
                    "decomposition_levels": 1,
                    "code_block_size": [16, 16],
                    "block_coder": "high_throughput",
                    "precincts": [[64, 64]],
                },
            }],
            "encoder": {
                "coding": {"decomposition_levels": 2},
                "quantization": [9, 0],
                "guard_bits": 3,
            },
        }),
        &Request::new(70, 41, &components).options(two_levels),
    );
}

/// Regions of interest, whose passes the first of two layers has room for.
fn regions(cases: &mut Cases) {
    let rectangle = |x, y, width, height| GeneralEncodeRegion::Rectangle {
        x,
        y,
        width,
        height,
    };
    let plane = Plane::new(40, 36, 8, false, 0);
    let array = cases.plane(&plane);
    let markers = GeneralEncodeMarkers::default()
        .with_quality_layers(GeneralEncodeLayers::Bytes(&[900, u64::MAX]));
    let encoder = json!({"layers": ["bytes", [900, null]]});
    for (name, python, region) in [
        ("region", [5, 6, 20, 9], rectangle(5, 6, 20, 9)),
        ("region-of-all", [0, 0, 40, 36], rectangle(0, 0, 40, 36)),
        ("region-of-nothing", [5, 6, 0, 9], rectangle(5, 6, 0, 9)),
        ("region-outside", [21, 6, 20, 9], rectangle(21, 6, 20, 9)),
        (
            "region-far-outside",
            [u32::MAX, 0, u32::MAX, 1],
            rectangle(u32::MAX, 0, u32::MAX, 1),
        ),
    ] {
        cases.add(
            name,
            json!({"image": {"component": array, "region": python}, "encoder": encoder}),
            &Request::new(40, 36, &[plane.component().with_region(region)]).markers(markers),
        );
    }

    // A disc, whose items need only differ from zero.
    let inside = |x: usize, y: usize| (x as i64 - 22).pow(2) + (y as i64 - 15).pow(2) < 90;
    let disc = |value: fn(usize) -> i64| {
        (0..40 * 36)
            .map(|index| match inside(index % 40, index / 40) {
                true => value(index),
                false => 0,
            })
            .collect::<Vec<_>>()
    };
    for (name, format, values) in [
        ("region-mask", "B", disc(|index| 1 + index as i64 % 255)),
        ("region-mask-signed", "b", disc(|_| -128)),
        ("region-mask-bool", "?", disc(|_| 1)),
        ("region-mask-empty", "?", vec![0; 40 * 36]),
    ] {
        let mask = cases.array(format, 1, &[36, 40], &values);
        let samples = items(&values, 1, false);
        let region = GeneralEncodeRegion::Mask {
            samples: &samples,
            stride_bytes: 40,
        };
        cases.add(
            name,
            json!({"image": {"component": array, "region": mask}, "encoder": encoder}),
            &Request::new(40, 36, &[plane.component().with_region(region)]).markers(markers),
        );
    }

    // One region of the image, in the rows and columns of each component.
    let colour = [0, 1, 2].map(|seed| Plane::new(40, 36, 8, false, seed));
    let components = colour
        .each_ref()
        .map(|plane| plane.component().with_region(rectangle(8, 12, 16, 8)));
    let image = colour
        .each_ref()
        .map(|plane| json!({"component": cases.plane(plane), "region": [8, 12, 16, 8]}));
    cases.add(
        "region-of-colour",
        json!({
            "image": image,
            "encoder": {
                "component_transform": true,
                "coding": {"block_coder": "high_throughput"},
                "tile_size": [32, 32],
            },
        }),
        &Request::new(40, 36, &components).options(
            GeneralEncodeOptions::default()
                .with_component_transform(true)
                .with_block_coder(GeneralEncodeBlockCoder::HighThroughput(
                    GeneralEncodeHtPasses::Cleanup,
                ))
                .with_tile_size(32, 32),
        ),
    );
    let chroma = Plane::new(20, 18, 8, false, 1);
    let mask = (0..20 * 18)
        .map(|index| index / 20 % 2)
        .collect::<Vec<i64>>();
    let samples = items(&mask, 1, false);
    let components = [
        plane.component().with_region(rectangle(8, 12, 16, 8)),
        chroma
            .component()
            .with_separation(2, 2)
            .with_region(GeneralEncodeRegion::Mask {
                samples: &samples,
                stride_bytes: 20,
            }),
        plane.component(),
    ];
    let image = json!([
        {"component": array, "region": [8, 12, 16, 8]},
        {
            "component": cases.plane(&chroma),
            "separation": [2, 2],
            "region": cases.array("B", 1, &[18, 20], &mask),
        },
        array,
    ]);
    cases.add(
        "regions-of-components",
        json!({"image": image}),
        &Request::new(40, 36, &components),
    );
    // Twenty-six bit-planes leave no room for a region's shift.
    let deep = Plane::new(16, 16, 26, false, 0);
    let array = cases.plane(&deep);
    cases.add(
        "region-too-deep",
        json!({"image": {
            "component": array, "precision": 26, "region": [1, 1, 2, 2],
        }}),
        &Request::new(
            16,
            16,
            &[deep.component().with_region(rectangle(1, 1, 2, 2))],
        ),
    );
}

/// Progressions, tile-parts and the optional markers.
fn markers(cases: &mut Cases) {
    let planes = [0, 1].map(|seed| Plane::new(40, 36, 8, false, seed));
    let components = [planes[0].component(), planes[1].component()];
    let image = json!([cases.plane(&planes[0]), cases.plane(&planes[1])]);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_tile_size(24, 20);
    let encoder = |more: Value| {
        let mut encoder = json!({"coding": {"decomposition_levels": 2}, "tile_size": [24, 20]});
        for (name, value) in more.as_object().unwrap() {
            encoder[name] = value.clone();
        }
        encoder
    };
    for (name, progression, parts_name, parts) in [
        (
            "LRCP",
            ProgressionOrder::Lrcp,
            "single",
            GeneralEncodeTileParts::Single,
        ),
        (
            "RLCP",
            ProgressionOrder::Rlcp,
            "by_resolution",
            GeneralEncodeTileParts::ByResolution,
        ),
        (
            "RPCL",
            ProgressionOrder::Rpcl,
            "by_resolution",
            GeneralEncodeTileParts::ByResolution,
        ),
        (
            "PCRL",
            ProgressionOrder::Pcrl,
            "single",
            GeneralEncodeTileParts::Single,
        ),
        (
            "CPRL",
            ProgressionOrder::Cprl,
            "by_component",
            GeneralEncodeTileParts::ByComponent,
        ),
    ] {
        cases.add(
            name,
            json!({
                "image": image,
                "encoder": encoder(json!({"progression": name, "tile_parts": parts_name})),
            }),
            &Request::new(40, 36, &components)
                .options(options.with_progression(progression).with_tile_parts(parts)),
        );
    }

    let comments = [
        GeneralEncodeComment::Latin(b"caf\xe9 \xa4"),
        GeneralEncodeComment::Binary(&[0, 255]),
    ];
    let binary = cases.write(&[0, 255]);
    let defaults = GeneralEncodeMarkers::default();
    for (name, python, markers) in [
        (
            "every-marker",
            json!({
                "start_of_packet": true, "end_of_packet_header": true,
                "tile_part_lengths": true, "packet_lengths": true,
                "comments": ["caf\u{e9} \u{20ac}", binary],
            }),
            defaults
                .with_start_of_packet(true)
                .with_end_of_packet_header(true)
                .with_tile_part_lengths(true)
                .with_packet_lengths(true)
                .with_comments(&comments),
        ),
        (
            "main-header",
            json!({"packet_headers": "main_header"}),
            defaults.with_packet_headers(GeneralEncodePacketHeaders::MainHeader),
        ),
        (
            "tile-part-headers",
            json!({"packet_headers": "tile_part_headers"}),
            defaults.with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders),
        ),
    ] {
        cases.add(
            name,
            json!({"image": image, "encoder": encoder(python)}),
            &Request::new(40, 36, &components)
                .options(options)
                .markers(markers),
        );
    }

    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp)
            .with_resolutions(0, 2)
            .with_end_layer(1),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_components(1, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Pcrl),
    ];
    let own = [GeneralEncodeVolume::new(ProgressionOrder::Rpcl)];
    let tiles = [GeneralEncodeTileProgression::new(2, &own)];
    cases.add(
        "volumes",
        json!({
            "image": image,
            "encoder": encoder(json!({
                "progression_volumes": [
                    {"progression": "RLCP", "resolutions": [0, 2], "end_layer": 1},
                    {"progression": "CPRL", "components": [1, 2]},
                    {"progression": "PCRL"},
                ],
                "tile_progressions": [[2, [{"progression": "RPCL"}]]],
                "layers": ["passes", [4, null]],
            })),
        }),
        &Request::new(40, 36, &components).options(options).markers(
            defaults
                .with_progression_volumes(&volumes)
                .with_tile_progressions(&tiles)
                .with_quality_layers(GeneralEncodeLayers::Passes(&[4, 255])),
        ),
    );
}

/// Every kind of quality layer, with each block coder, and the limits.
fn layers(cases: &mut Cases) {
    let plane = Plane::new(64, 64, 8, false, 0);
    let image = cases.plane(&plane);
    let components = [plane.component()];
    for (coder_name, coder) in [
        ("classic", GeneralEncodeBlockCoder::Classic),
        (
            "high_throughput",
            GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
        ),
        (
            "mixed",
            GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Cleanup),
        ),
    ] {
        for (kind, numbers, layers) in [
            (
                "passes",
                json!([1, 7, null]),
                GeneralEncodeLayers::Passes(&[1, 7, 255]),
            ),
            (
                "bytes",
                json!([600, 1500, null]),
                GeneralEncodeLayers::Bytes(&[600, 1500, u64::MAX]),
            ),
            (
                "millibits_per_sample",
                json!([1000, 2500]),
                GeneralEncodeLayers::MillibitsPerSample(&[1000, 2500]),
            ),
            (
                "psnr_millidecibels",
                json!([20_000, 31_500, null]),
                GeneralEncodeLayers::PsnrMillidecibels(&[20_000, 31_500, u32::MAX]),
            ),
        ] {
            cases.add(
                &format!("{coder_name}-{kind}"),
                json!({
                    "image": image,
                    "encoder": {
                        "coding": {"block_coder": coder_name, "code_block_size": [16, 16]},
                        "layers": [kind, numbers],
                    },
                }),
                &Request::new(64, 64, &components)
                    .options(
                        GeneralEncodeOptions::default()
                            .with_code_block_exponents(4, 4)
                            .with_block_coder(coder),
                    )
                    .markers(GeneralEncodeMarkers::default().with_quality_layers(layers)),
            );
        }
    }
    let control = GeneralEncodeControl::default()
        .with_max_threads(3)
        .with_max_working_bytes(1 << 30)
        .with_max_output_bytes(1 << 20);
    cases.add(
        "limits",
        json!({
            "image": image,
            "encoder": {
                "max_threads": 3, "max_working_bytes": 1 << 30, "max_output_bytes": 1 << 20,
            },
        }),
        &Request::new(64, 64, &components).control(control),
    );
}

/// The digital cinema profiles, and requests that break them.
fn profiles(cases: &mut Cases) {
    let planes = [0, 1, 2].map(|seed| Plane::new(64, 36, 12, false, seed));
    let components = [0, 1, 2].map(|index: usize| planes[index].component());
    let image = cases.array("H", 2, &[36, 64, 3], &interleave(&planes));
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    let options = GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents(precincts)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent)
        .with_component_transform(true);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_resolutions(0, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_resolutions(2, 3),
    ];
    let markers = GeneralEncodeMarkers::default()
        .with_tile_part_lengths(true)
        .with_quality_layers(GeneralEncodeLayers::Bytes(&[u64::MAX]));
    let two_volumes = markers.with_progression_volumes(&volumes);
    let rate = GeneralEncodeFrameRate::new;
    let ntsc = GeneralEncodeProfile::Cinema2k(rate(24_000, 1001));
    for (name, python, profile, markers) in [
        (
            "cinema-2k",
            json!(["cinema_2k", [24_000, 1001]]),
            ntsc,
            markers,
        ),
        (
            "cinema-4k",
            json!(["cinema_4k", [30, 1]]),
            GeneralEncodeProfile::Cinema4k(rate(30, 1)),
            two_volumes,
        ),
        (
            "cinema-4k-rate",
            json!(["cinema_4k", [48, 1]]),
            GeneralEncodeProfile::Cinema4k(rate(48, 1)),
            two_volumes,
        ),
        (
            "cinema-no-seconds",
            json!(["cinema_2k", [24, 0]]),
            GeneralEncodeProfile::Cinema2k(rate(24, 0)),
            markers,
        ),
        // Volumes that only 4K has.
        (
            "cinema-2k-volumes",
            json!(["cinema_2k", [24_000, 1001]]),
            ntsc,
            two_volumes,
        ),
    ] {
        let mut encoder = json!({
            "coding": {
                "decomposition_levels": 2,
                "code_block_size": [32, 32],
                "precincts": [[128, 128], [256, 256], [256, 256]],
            },
            "progression": "CPRL",
            "tile_parts": "by_component",
            "component_transform": true,
            "tile_part_lengths": true,
            "layers": ["bytes", [null]],
            "profile": python,
        });
        if !markers.progression_volumes.is_empty() {
            encoder["progression_volumes"] = json!([
                {"progression": "CPRL", "resolutions": [0, 2]},
                {"progression": "CPRL", "resolutions": [2, 3]},
            ]);
        }
        cases.add(
            name,
            json!({"image": image, "encoder": encoder, "call": {"precision": 12}}),
            &Request::new(64, 36, &components)
                .options(options.with_profile(profile))
                .markers(markers),
        );
    }
}

/// A synthetic version 4.3 input profile of grey data with an identity curve.
fn grey_profile() -> Vec<u8> {
    icc_profile::profile(
        b"scnr",
        b"GRAY",
        &[
            (
                b"wtpt",
                icc_profile::element(b"XYZ ", &icc_profile::illuminant()),
            ),
            (b"kTRC", icc_profile::element(b"curv", &[0; 4])),
        ],
    )
}

/// JP2 and JPH files with every box that the facade writes.
fn files(cases: &mut Cases) {
    let grey = Plane::new(19, 11, 8, false, 0);
    let grey_array = cases.plane(&grey);
    let one = [grey.component()];
    let colour = [0, 1, 2, 3].map(|seed| Plane::new(19, 11, 8, false, seed));
    let colour_array = cases.array("B", 1, &[11, 19, 4], &interleave(&colour));
    let rgb_array = cases.array("B", 1, &[11, 19, 3], &interleave(&colour[..3]));
    let four = [0, 1, 2, 3].map(|index: usize| colour[index].component());
    let ht = GeneralEncodeOptions::default().with_block_coder(
        GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
    );
    let ht_json = json!({"coding": {"block_coder": "high_throughput"}});
    let classic = GeneralEncodeOptions::default();
    let profile = grey_profile();
    let profile_file = cases.write(&profile);

    let jp2 = |color| FileWriteOptions::new(FileFormat::Jp2, color);
    let jph = |color| FileWriteOptions::new(FileFormat::Jph, color);
    for (name, file, options, python, encoder) in [
        (
            "jp2-grey",
            jp2(FileColor::Grayscale),
            classic,
            json!({"color": "grayscale"}),
            json!({}),
        ),
        (
            "jph-grey",
            jph(FileColor::Grayscale),
            ht,
            json!({"color": "grayscale", "format": "jph"}),
            ht_json.clone(),
        ),
        (
            "jp2-profile",
            jp2(FileColor::RestrictedIccProfile(&profile)),
            classic,
            json!({"color": ["restricted_icc", profile_file]}),
            json!({}),
        ),
        (
            "jph-profile",
            jph(FileColor::AnyIccProfile(&profile)),
            ht,
            json!({"color": ["any_icc", profile_file], "format": "jph"}),
            ht_json.clone(),
        ),
        (
            "jph-unspecified",
            jph(FileColor::Unspecified),
            ht,
            json!({"color": "unspecified", "format": "jph"}),
            ht_json.clone(),
        ),
        // Refusals of the facade's: a format that does not hold the block
        // coder, and a colour of more channels than there are.
        (
            "jp2-of-ht",
            jp2(FileColor::Grayscale),
            ht,
            json!({"color": "grayscale"}),
            ht_json.clone(),
        ),
        (
            "too-few-channels",
            jp2(FileColor::Srgb),
            classic,
            json!({"color": "srgb"}),
            json!({}),
        ),
    ] {
        cases.add(
            name,
            json!({"image": grey_array, "encoder": encoder, "file": python}),
            &Request::new(19, 11, &one).options(options).file(file),
        );
    }
    for (name, color, format, python) in [
        ("jp2-srgb", FileColor::Srgb, "jp2", "srgb"),
        ("jph-sycc", FileColor::Sycc, "jph", "sycc"),
    ] {
        let (options, encoder, file) = match format {
            "jp2" => (classic, json!({}), jp2(color)),
            _ => (ht, ht_json.clone(), jph(color)),
        };
        cases.add(
            name,
            json!({
                "image": rgb_array,
                "encoder": encoder,
                "file": {"color": python, "format": format},
            }),
            &Request::new(19, 11, &four[..3]).options(options).file(file),
        );
    }

    // Blue, green, red and opacity, both resolutions and every kind of
    // metadata.
    let channels = [
        FileChannelDefinition::color(0, 3),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 1),
        FileChannelDefinition::opacity(3),
    ];
    let capture = GridResolution::new((300, 7, 2), (301, 8, -1));
    let display = GridResolution::new((5, 1, 0), (6, 1, 0));
    let resolution = |grid: GridResolution| super::grid(Some(&grid));
    let id = *b"an identifier...";
    let metadata = [
        FileMetadata::Xml(b"<a/>"),
        FileMetadata::Uuid { id, data: b"data" },
        FileMetadata::UuidInfo {
            ids: &[id, [7; 16]],
            url: "https://example.org/",
        },
        FileMetadata::IntellectualProperty(b"rights"),
    ];
    let formats = [SampleFormat::U8; 4];
    let id_file = cases.write(&id);
    let python = json!({
        "color": "srgb",
        "channels": [
            [0, "color", 3], [1, "color", 2], [2, "color", 1], [3, "opacity", "image"],
        ],
        "capture_resolution": resolution(capture),
        "display_resolution": resolution(display),
        "metadata": [
            ["xml", cases.write(b"<a/>")],
            ["uuid", id_file, cases.write(b"data")],
            ["uuid_info", [id_file, cases.write(&[7; 16])], "https://example.org/"],
            ["intellectual_property", cases.write(b"rights")],
        ],
        "header": [19, 11, [[8, false], [8, false], [8, false], [8, false]]],
    });
    let file = jp2(FileColor::Srgb)
        .with_channels(&channels)
        .with_resolution(ResolutionInfo::new(Some(capture), Some(display)))
        .with_metadata(&metadata)
        .with_header(FileImageHeader::new(19, 11, &formats));
    cases.add(
        "every-box",
        json!({"image": colour_array, "file": python.clone()}),
        &Request::new(19, 11, &four).file(file),
    );
    let wrong = FileImageHeader::new(19, 12, &formats);
    let mut wrong_python = python.clone();
    wrong_python["header"][1] = 12.into();
    cases.add(
        "wrong-header",
        json!({"image": colour_array, "file": wrong_python}),
        &Request::new(19, 11, &four).file(file.with_header(wrong)),
    );

    // Channels of the other kinds, in a JPH file, with one resolution.
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::new(
            1,
            FileChannelKind::PremultipliedOpacity,
            FileChannelAssociation::Color(1),
        ),
        FileChannelDefinition::new(
            2,
            FileChannelKind::Unspecified,
            FileChannelAssociation::None,
        ),
        FileChannelDefinition::new(
            3,
            FileChannelKind::ApplicationDefined,
            FileChannelAssociation::Color(1),
        ),
    ];
    cases.add(
        "other-channels",
        json!({
            "image": colour_array,
            "encoder": ht_json,
            "file": {
                "color": "grayscale",
                "format": "jph",
                "channels": [
                    [0, "color", 1], [1, "premultiplied_opacity", 1],
                    [2, "unspecified", null], [3, "application_defined", 1],
                ],
                "display_resolution": resolution(display),
            },
        }),
        &Request::new(19, 11, &four).options(ht).file(
            jph(FileColor::Grayscale)
                .with_channels(&channels)
                .with_resolution(ResolutionInfo::new(None, Some(display))),
        ),
    );

    // Two bits that index a palette, and a component that is a channel.
    let index = Plane::new(19, 11, 2, false, 0);
    let components = [index.component(), grey.component()];
    let columns = [SampleFormat::U8; 3];
    let values = [0, 0, 0, 255, 160, 0, 1, 2, 3, 250, 251, 252];
    let mapping = [
        FileChannelSource::Palette {
            component: 0,
            column: 0,
        },
        FileChannelSource::Palette {
            component: 0,
            column: 1,
        },
        FileChannelSource::Palette {
            component: 0,
            column: 2,
        },
        FileChannelSource::Component(1),
    ];
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::opacity(3),
    ];
    let image = json!([{"component": cases.plane(&index), "precision": 2}, grey_array]);
    let palette = json!({
        "columns": [[8, false], [8, false], [8, false]],
        "entries": [[0, 0, 0], [255, 160, 0], [1, 2, 3], [250, 251, 252]],
        "mapping": [[0, 0], [0, 1], [0, 2], 1],
    });
    cases.add(
        "palette",
        json!({
            "image": image,
            "file": {
                "color": "srgb",
                "palette": palette,
                "channels":
                    [[0, "color", 1], [1, "color", 2], [2, "color", 3], [3, "opacity", "image"]],
            },
        }),
        &Request::new(19, 11, &components).file(
            jp2(FileColor::Srgb)
                .with_palette(FilePalette::new(&columns, &values, &mapping))
                .with_channels(&channels),
        ),
    );

    let codestream = cases
        .add(
            "raw",
            json!({"image": colour_array}),
            &Request::new(19, 11, &four),
        )
        .unwrap();
    cases.wrap("wrap", python, &codestream, &file);
    let grayscale = json!({"color": "grayscale"});
    let options = jp2(FileColor::Grayscale);
    for (name, damaged) in [
        ("wrap-truncated", &codestream[..codestream.len() / 2]),
        ("wrap-empty", &[]),
        ("wrap-trailing", &[&codestream[..], &[0]].concat()),
        ("wrap-text", b"not a codestream"),
    ] {
        cases.wrap(name, grayscale.clone(), damaged, &options);
    }
}

/// Requests that the facade refuses.
fn refusals(cases: &mut Cases) {
    let plane = Plane::new(20, 12, 8, false, 0);
    let array = cases.plane(&plane);
    let components = [plane.component()];
    let defaults = GeneralEncodeOptions::default();
    for (name, encoder, options) in [
        (
            "levels",
            json!({"coding": {"decomposition_levels": 33}}),
            defaults.with_decomposition_levels(33),
        ),
        (
            "block",
            json!({"coding": {"code_block_size": [2, 64]}}),
            defaults.with_code_block_exponents(1, 6),
        ),
        (
            "tile-size",
            json!({"tile_size": [0, 4]}),
            defaults.with_tile_size(0, 4),
        ),
        (
            "tile-origin",
            json!({"tile_origin": [1, 0]}),
            defaults.with_tile_origin(1, 0),
        ),
        (
            "transform",
            json!({"component_transform": true}),
            defaults.with_component_transform(true),
        ),
    ] {
        cases.add(
            name,
            json!({"image": array, "encoder": encoder}),
            &Request::new(20, 12, &components).options(options),
        );
    }
    let separated = [plane.component().with_separation(0, 1)];
    cases.add(
        "separation",
        json!({
            "image": {"component": array, "separation": [0, 1]},
            "call": {"size": [20, 12]},
        }),
        &Request::new(20, 12, &separated),
    );
    for (name, bits) in [("no-bits", 0), ("too-many-bits", 28)] {
        let wide = GeneralEncodeComponent::new(bits, false, &[], 80);
        let python = cases.array("I", 4, &[12, 20], &plane.values);
        cases.add(
            name,
            json!({"image": python, "call": {"precision": bits}}),
            &Request::new(20, 12, &[wide]),
        );
    }

    // One sample outside 12 bits, in the two bytes of an item that the facade
    // takes or in the two that it does not. It sees the first kind in all.
    for (name, format, signed, value) in [
        ("sample", "I", false, 1 << 12),
        ("sample-high", "I", false, 1 << 20),
        ("sample-high-big", ">I", false, 1 << 20),
        ("sample-signed", "i", true, 1 << 11),
        ("sample-signed-high", "i", true, 1 << 16),
        ("sample-signed-extension", "i", true, 0xffff),
        ("sample-signed-low-big", ">i", true, -(1 << 16)),
    ] {
        let mut values = vec![0; 20 * 12];
        values[4 * 20 + 7] = value;
        let python = cases.array(format, 4, &[12, 20], &values);
        values[4 * 20 + 7] = if signed { 1 << 11 } else { 1 << 12 };
        let plane = Plane::of(20, 12, 12, signed, values);
        cases.add(
            name,
            json!({"image": python, "call": {"precision": 12}}),
            &Request::new(20, 12, &[plane.component()]),
        );
    }

    let markers = |layers| GeneralEncodeMarkers::default().with_quality_layers(layers);
    for (name, python, markers) in [
        (
            "layer-too-small",
            json!(["bytes", [20, 4000]]),
            markers(GeneralEncodeLayers::Bytes(&[20, 4000])),
        ),
        (
            "layer-too-high",
            json!(["psnr_millidecibels", [30_000, 2_000_000]]),
            markers(GeneralEncodeLayers::PsnrMillidecibels(&[30_000, 2_000_000])),
        ),
        (
            "layers-falling",
            json!(["passes", [2, 1]]),
            markers(GeneralEncodeLayers::Passes(&[2, 1])),
        ),
        (
            "no-layers",
            json!(["passes", []]),
            markers(GeneralEncodeLayers::Passes(&[])),
        ),
    ] {
        cases.add(
            name,
            json!({
                "image": array,
                "encoder": {"layers": python, "quantization": [8, 0]},
            }),
            &Request::new(
                20,
                12,
                &[plane
                    .component()
                    .with_quantization(GeneralEncodeQuantization::ScalarDerived(step(8, 0)))],
            )
            .markers(markers),
        );
    }
    let control = GeneralEncodeControl::default();
    for (name, python, control) in [
        (
            "working-bytes",
            json!({"max_working_bytes": 1000}),
            control.with_max_working_bytes(1000),
        ),
        (
            "output-bytes",
            json!({"max_output_bytes": 90}),
            control.with_max_output_bytes(90),
        ),
        (
            "no-threads",
            json!({"max_threads": 0}),
            control.with_max_threads(0),
        ),
    ] {
        cases.add(
            name,
            json!({"image": array, "encoder": python}),
            &Request::new(20, 12, &components).control(control),
        );
    }
}
