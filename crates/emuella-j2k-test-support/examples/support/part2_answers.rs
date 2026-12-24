//! The encodes of `part2_fixtures.rs` in Python's words, and what the facade
//! says of each: its bytes or its refusal, what it needs, the depths of its
//! components, the image that is read back and a JPX file of it. JSON has no
//! words for some numbers, which are strings.

use std::path::{Path, PathBuf};

use emuella_j2k::{
    GeneralEncodeControl, GeneralEncodeSplit as Part2Split, J2kError, PartialDecodeOptions,
    decode_partial, general_encode_component_depths, general_encode_decorrelation,
    general_encode_requirements,
};
use serde_json::{Value, json};

use super::capi::{
    PART2_HEIGHT, PART2_WIDTH, Part2Case, Part2Deadzone, Part2Kernel, Part2Numbers, Part2Own,
    Part2Parameters, Part2Point, Part2Splits, Part2Steps, part2_alone, part2_jpx, part2_refused,
    part2_together,
};
use super::decoded;
use super::encoding::refusal;

struct Files {
    destination: PathBuf,
    written: usize,
}

impl Files {
    fn write(&mut self, bytes: &[u8]) -> Value {
        self.written += 1;
        let name = format!("part2-{}.bin", self.written);
        std::fs::write(self.destination.join(&name), bytes).unwrap();
        json!({"file": name})
    }

    fn answer(&mut self, result: Result<Vec<u8>, J2kError>) -> Value {
        match result {
            Ok(bytes) => self.write(&bytes),
            Err(error) => refusal(&error),
        }
    }
}

fn real(value: f64) -> Value {
    if value.is_finite() {
        json!(value)
    } else {
        json!(value.to_string())
    }
}

fn numbers(numbers: &Part2Numbers) -> Value {
    let reals = |values: &mut dyn Iterator<Item = f64>| Value::Array(values.map(real).collect());
    match numbers {
        Part2Numbers::Unsigned8(values) => json!(["unsigned_8", values]),
        Part2Numbers::Signed16(values) => json!(["signed_16", values]),
        Part2Numbers::Signed32(values) => json!(["signed_32", values]),
        Part2Numbers::Float32(values) => {
            json!([
                "float_32",
                reals(&mut values.iter().map(|one| f64::from(*one)))
            ])
        }
        Part2Numbers::Float64(values) => json!(["float_64", reals(&mut values.iter().copied())]),
    }
}

fn splits(splits: &[Part2Split]) -> Vec<&'static str> {
    let name = |split: &Part2Split| match split {
        Part2Split::None => "none",
        Part2Split::Both => "both",
        Part2Split::Horizontal => "horizontal",
        Part2Split::Vertical => "vertical",
        _ => panic!("a split without a name"),
    };
    splits.iter().map(name).collect()
}

fn decomposition(own: &Part2Splits) -> Value {
    json!({
        "splits": splits(&own.splits),
        "depths": own.depths,
        "structure": splits(&own.structure),
        "sub_band_gains": own.decomposition().sub_band_gains(),
    })
}

fn component(own: &Part2Own) -> Value {
    json!({
        "point_transform": match &own.point {
            Part2Point::None => Value::Null,
            Part2Point::SignMagnitude => json!("sign_magnitude"),
            Part2Point::Gamma([exponent, toe_slope, threshold, a, b], coded_bits) => json!({
                "gamma": {
                    "exponent": exponent,
                    "toe_slope": toe_slope,
                    "threshold": threshold,
                    "continuity_a": a,
                    "continuity_b": b,
                    "coded_bits": coded_bits,
                },
            }),
            Part2Point::Table { range, precision, values, coded_bits, coded_signed } => json!({
                "table": {
                    "precision": precision,
                    "values": values,
                    "coded_bits": coded_bits,
                    "coded_signed": coded_signed,
                    "minimum": range.0,
                    "maximum": range.1,
                },
            }),
        },
        "deadzone": match &own.deadzone {
            Part2Deadzone::Standard => Value::Null,
            Part2Deadzone::Derived(one) => json!(one),
            Part2Deadzone::Expounded(all) => json!(all),
        },
        "trellis": own.trellis,
        "decomposition": own.decomposition.as_ref().map(decomposition),
        "kernel": match &own.kernel {
            None => Value::Null,
            Some(Part2Kernel::Reversible(starts_odd, steps)) => {
                json!({"reversible": {"steps": steps, "starts_odd": starts_odd}})
            }
            Some(Part2Kernel::Irreversible(starts_odd, scale, steps)) => {
                let steps = steps.iter().map(|step| step.iter().copied().map(real).collect());
                json!({"irreversible": {
                    "steps": Value::Array(steps.collect()),
                    "scale": real(*scale),
                    "starts_odd": starts_odd,
                }})
            }
        },
    })
}

fn part2(own: &Part2Parameters) -> Value {
    let stages = own.stages.iter().map(|stage| {
        let collections = stage.iter().map(|collection| {
            json!({
                "inputs": collection.inputs,
                "outputs": collection.outputs,
                "array": collection.array.as_ref().map(numbers),
                "offsets": collection.offsets.as_ref().map(numbers),
            })
        });
        Value::Array(collections.collect())
    });
    json!({
        "bypass_start": (own.bypass_start != 0).then_some(own.bypass_start),
        "dc_offsets": own.dc_offsets.as_ref().map(numbers),
        "components": own.components.iter().map(component).collect::<Vec<_>>(),
        "component_stages": Value::Array(stages.collect()),
    })
}

fn described(case: &Part2Case, files: &mut Files) -> Value {
    let image = case.planes.iter().map(|plane| {
        let format = match (plane.bits, plane.signed) {
            (..=8, false) => "B",
            (..=8, true) => "b",
            (_, false) => "H",
            (_, true) => "h",
        };
        json!({
            "component": {
                "samples": files.write(&plane.samples),
                "format": format,
                "shape": [case.height, case.width],
            },
            "precision": plane.bits,
            "quantization": match &plane.steps {
                Part2Steps::Reversible => json!("reversible"),
                Part2Steps::Derived(exponent, mantissa) => json!([exponent, mantissa]),
                Part2Steps::Expounded(steps) => json!(steps),
            },
        })
    });
    let image: Vec<_> = image.collect();
    let layers = case.passes.as_ref().map(|passes| {
        let passes = passes.iter().map(|one| (*one != u8::MAX).then_some(*one));
        json!(["passes", passes.collect::<Vec<_>>()])
    });
    json!({
        "name": case.name,
        "image": image,
        "encoder": {
            "coding": {
                "decomposition_levels": case.levels,
                "code_block_style": if case.bypass { &["bypass"][..] } else { &[] },
                "block_coder": if case.high_throughput { "high_throughput" } else { "classic" },
            },
            "component_transform": case.component_transform,
            "tile_size": case.tile,
            "layers": layers,
            "part2": part2(&case.part2),
        },
        "requirements": match case.with(general_encode_requirements) {
            Ok(needs) => json!({
                "component_samples": needs.component_samples,
                "code_blocks": needs.code_blocks,
                "working_bytes": needs.working_bytes,
            }),
            Err(error) => refusal(&error),
        },
        "depths": case.with(|image, _, markers| {
            match general_encode_component_depths(image, &markers.part2) {
                Ok(depths) => json!(depths),
                Err(error) => refusal(&error),
            }
        }),
        "result": files.answer(case.encode()),
    })
}

pub fn write(destination: &Path) {
    let mut files = Files {
        destination: destination.to_owned(),
        written: 0,
    };
    let mut encoded = Vec::new();
    let mut decorrelations = Vec::new();
    for case in part2_alone().into_iter().chain(part2_together()) {
        let mut described = described(&case, &mut files);
        let bytes = case.encode().unwrap();
        let image = decode_partial(&bytes, &PartialDecodeOptions::default());
        described["decode"] = decoded(image, destination, &format!("part2-{}.planes", case.name));
        described["jpx"] = files.answer(emuella_j2k::write_jpx(&part2_jpx(&case)));
        encoded.push(described);
        if case.planes.len() == 3 {
            // All of them, and fewer in another order.
            for (components, kept) in [(&[0_u16, 1, 2][..], 3), (&[2, 0], 1)] {
                let control = GeneralEncodeControl::default();
                let found = case.with(|image, _, markers| {
                    general_encode_decorrelation(image, &markers.part2, components, kept, &control)
                });
                let found = found.unwrap();
                decorrelations.push(json!({
                    "case": case.name,
                    "components": components,
                    "kept": kept,
                    "array": found.array,
                    "offsets": found.offsets,
                    "variances": found.variances,
                }));
            }
        }
    }
    let refused = part2_refused().into_iter().map(|(case, says)| {
        let mut described = described(&case, &mut files);
        described["says"] = says.into();
        described
    });
    let answers = json!({
        "size": [PART2_WIDTH, PART2_HEIGHT],
        "encoded": encoded,
        "refused": refused.collect::<Vec<_>>(),
        "decorrelations": decorrelations,
    });
    std::fs::write(
        destination.join("part2_encoding.json"),
        serde_json::to_string_pretty(&answers).unwrap(),
    )
    .unwrap();
}
