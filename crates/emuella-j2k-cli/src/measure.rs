//! `measure-pgx`: how far every component of a decoded image is from its PGX
//! reference. It takes no limit and returns no verdict, for references whose
//! source states neither.

use super::{
    ErrorAggregates, MAX_COMPARISON_SAMPLES, MAX_INPUT_BYTES, MAX_REFERENCE_BYTES, PgxImage,
    compare_samples, comparison_limits, decoded_logical_samples, parse_max_threads, parse_pgx,
    read_bounded_scrubbed, report_refusal, usage,
};
use emuella_j2k_core::{
    ComponentLayout, ComponentSelection, DecodeMode, DecodeOptions, Image, ImageData, J2kError,
    UnsupportedFeature, decode_with_route,
};
use std::ffi::OsString;
use std::path::PathBuf;

/// More components than SIZ or CBD can declare.
const MAX_REFERENCES: usize = 16_384;

#[derive(Debug, PartialEq)]
pub(super) struct Arguments {
    pub(super) max_threads: Option<usize>,
    pub(super) input: PathBuf,
    /// The reference of each output component, in component order.
    pub(super) references: Vec<PathBuf>,
}

pub(super) fn parse_arguments(arguments: Vec<OsString>) -> Result<Arguments, String> {
    let mut arguments = arguments.into_iter().peekable();
    let max_threads = arguments
        .next_if(|argument| argument == "--max-threads")
        .map(|_| {
            let value = arguments.next().and_then(|value| value.into_string().ok());
            parse_max_threads(&value.ok_or("--max-threads requires a value")?)
        })
        .transpose()?;
    let input = arguments.next().ok_or_else(|| usage().to_owned())?.into();
    let references = arguments.map(PathBuf::from).collect::<Vec<_>>();
    if references.is_empty() || references.len() > MAX_REFERENCES {
        return Err(format!(
            "measure-pgx takes 1 to {MAX_REFERENCES} references"
        ));
    }
    Ok(Arguments {
        max_threads,
        input,
        references,
    })
}

#[derive(Debug, PartialEq)]
pub(super) struct ComponentMeasurement {
    pub(super) route: &'static str,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) bits_per_sample: u8,
    pub(super) signed: bool,
    pub(super) errors: ErrorAggregates,
}

#[derive(Debug, PartialEq)]
pub(super) enum Measurement {
    Measured(Vec<ComponentMeasurement>),
    /// The codec does not implement what the codestream needs.
    Refused(UnsupportedFeature, String),
}

/// Decode every component of `codestream` at full resolution, with every
/// layer and after the component transformations it signals, and measure
/// component `i` against the image that `reference(i)` returns. A component
/// must have the size, precision and signedness of its reference, and there
/// must be one for each of the `references`.
pub(super) fn measure(
    codestream: &[u8],
    references: usize,
    max_threads: Option<usize>,
    mut reference: impl FnMut(usize) -> Result<PgxImage, String>,
) -> Result<Measurement, String> {
    let options = DecodeOptions::default()
        .with_allow_best_effort_backend_decode(false)
        .with_mode(DecodeMode::Components)
        .with_requested_components(ComponentSelection::All)
        .with_max_quality_layers(None)
        .with_target_layout(ComponentLayout::Planar)
        .with_limits(comparison_limits(max_threads));
    let (decoded, route) = match decode_with_route(codestream, &options) {
        Ok(decoded) => decoded,
        Err(J2kError::Unsupported { feature, detail }) => {
            return Ok(Measurement::Refused(feature, detail));
        }
        Err(error) => return Err(format!("decode failed: {error}")),
    };
    let Image {
        component_info,
        data: ImageData::Planes(planes),
        ..
    } = decoded
    else {
        return Err("decode did not produce planes".to_owned());
    };
    if planes.len() != component_info.len() {
        return Err("decode did not produce one plane for each component".to_owned());
    }
    if planes.len() != references {
        return Err(format!(
            "the codestream decodes to {} components, not one for each of {references} references",
            planes.len()
        ));
    }
    let mut samples = 0_u64;
    let mut measured = Vec::with_capacity(references);
    for (index, (plane, info)) in planes.into_iter().zip(&component_info).enumerate() {
        samples = samples.saturating_add(u64::from(info.width) * u64::from(info.height));
        if samples > MAX_COMPARISON_SAMPLES {
            return Err("the image exceeds the worker's sample bound".to_owned());
        }
        let expected = reference(index)?;
        let format = info.sample_format;
        if (
            info.width,
            info.height,
            format.bits_per_sample,
            format.signed,
        ) != (
            expected.width,
            expected.height,
            expected.bits_per_sample,
            expected.signed,
        ) {
            return Err(format!(
                "component {index} and its reference differ in size, precision or signedness"
            ));
        }
        measured.push(ComponentMeasurement {
            route: route.name(),
            width: info.width,
            height: info.height,
            bits_per_sample: format.bits_per_sample,
            signed: format.signed,
            errors: compare_samples(&decoded_logical_samples(&plane, format)?, &expected.samples)?,
        });
    }
    Ok(Measurement::Measured(measured))
}

/// Print one record for each component, or the codec's refusal. Nothing is
/// printed where any component cannot be measured.
pub(super) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let arguments = parse_arguments(arguments)?;
    let codestream = read_bounded_scrubbed(&arguments.input, MAX_INPUT_BYTES, "input")?;
    let measurement = measure(
        &codestream,
        arguments.references.len(),
        arguments.max_threads,
        |index| {
            parse_pgx(&read_bounded_scrubbed(
                &arguments.references[index],
                MAX_REFERENCE_BYTES,
                "reference",
            )?)
        },
    )?;
    let components = match measurement {
        Measurement::Measured(components) => components,
        Measurement::Refused(feature, detail) => return report_refusal(feature, &detail),
    };
    for (index, component) in components.iter().enumerate() {
        println!(
            "component={index} route={} width={} height={} bits_per_sample={} signed={} samples={} peak_error={} mean_squared_error={:e}",
            component.route,
            component.width,
            component.height,
            component.bits_per_sample,
            component.signed,
            component.errors.samples,
            component.errors.peak_error,
            component.errors.mean_squared_error,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use emuella_j2k_core::{
        ColorModel, EncodeOptions, ImageInfo, ImageView, OutputFormat, SampleFormat, encode,
    };

    const WIDTH: u32 = 7;
    const HEIGHT: u32 = 5;

    fn plane(component: u8) -> Vec<u8> {
        (0..(WIDTH * HEIGHT) as u8)
            .map(|index| index.wrapping_mul(29) ^ component.wrapping_mul(61))
            .collect()
    }

    fn codestream() -> Vec<u8> {
        let info = ImageInfo::new(
            WIDTH,
            HEIGHT,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let planes = [plane(0), plane(1), plane(2)];
        let samples = (0..planes[0].len())
            .flat_map(|index| planes.iter().map(move |plane| plane[index]))
            .collect::<Vec<_>>();
        encode(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: 3 * WIDTH as usize,
            },
            &EncodeOptions::default().with_format(OutputFormat::J2kCodestream),
        )
        .unwrap()
    }

    fn reference(component: usize) -> PgxImage {
        PgxImage {
            width: WIDTH,
            height: HEIGHT,
            bits_per_sample: 8,
            signed: false,
            samples: plane(component as u8).into_iter().map(i64::from).collect(),
        }
    }

    #[test]
    fn measures_each_component_against_its_own_reference() {
        let measured = measure(&codestream(), 3, None, |index| {
            let mut reference = reference(index);
            if index == 1 {
                // Errors of 3 and 5: a mean of 34 / 35.
                for (sample, error) in [(4, 3), (30, 5)] {
                    let value = &mut reference.samples[sample];
                    *value += if *value < 128 { error } else { -error };
                }
            }
            Ok(reference)
        })
        .unwrap();
        let Measurement::Measured(measured) = measured else {
            panic!("{measured:?}");
        };
        let errors = measured
            .iter()
            .map(|component| {
                assert_eq!((component.width, component.height), (WIDTH, HEIGHT));
                let errors = component.errors;
                (errors.samples, errors.peak_error, errors.mean_squared_error)
            })
            .collect::<Vec<_>>();
        assert_eq!(errors, [(35, 0, 0.0), (35, 5, 34.0 / 35.0), (35, 0, 0.0)]);
    }

    #[test]
    fn needs_a_like_reference_for_every_component() {
        let codestream = codestream();
        for references in [2, 4] {
            let error = measure(&codestream, references, None, |index| Ok(reference(index)));
            assert!(error.unwrap_err().contains("decodes to 3 components"));
        }
        let changes: [fn(&mut PgxImage); 4] = [
            |reference| reference.width = HEIGHT,
            |reference| reference.height = WIDTH,
            |reference| reference.bits_per_sample = 7,
            |reference| reference.signed = true,
        ];
        for change in changes {
            let error = measure(&codestream, 3, None, |index| {
                let mut reference = reference(index);
                if index == 2 {
                    change(&mut reference);
                }
                Ok(reference)
            });
            assert!(error.unwrap_err().contains("component 2 and its reference"));
        }
        assert_eq!(
            measure(&codestream, 3, None, |_| Err("absent".to_owned())),
            Err("absent".to_owned())
        );
        assert!(measure(&codestream[..40], 3, None, |index| Ok(reference(index))).is_err());
    }

    #[test]
    fn reports_a_typed_refusal_apart_from_a_failure() {
        // A shaped region of interest of Part 2, declared by Rsiz and signalled
        // after SIZ.
        let mut codestream = codestream();
        codestream[6..8].copy_from_slice(&0x8400_u16.to_be_bytes());
        let after_siz = 4 + usize::from(u16::from_be_bytes([codestream[4], codestream[5]]));
        let mut region = vec![0xff, 0x5e, 0, 21, 0, 1, 3];
        region.extend([0, 0, 2, 2].map(u32::to_be_bytes).concat());
        codestream.splice(after_siz..after_siz, region);
        let measured = measure(&codestream, 3, None, |index| Ok(reference(index)));
        assert!(
            matches!(measured, Ok(Measurement::Refused(..))),
            "{measured:?}"
        );
    }

    #[test]
    fn takes_threads_then_the_input_and_its_references() {
        let parse = |arguments: &[&str]| {
            parse_arguments(arguments.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert_eq!(
            parse(&["--max-threads", "4", "in", "a", "b"]),
            Ok(Arguments {
                max_threads: Some(4),
                input: "in".into(),
                references: vec!["a".into(), "b".into()],
            })
        );
        assert_eq!(parse(&["in", "a"]).unwrap().max_threads, None);
        for refused in [
            &[][..],
            &["in"],
            &["--max-threads"],
            &["--max-threads", "0", "in", "a"],
            &["--max-threads", "4", "in"],
        ] {
            assert!(parse(refused).is_err(), "{refused:?}");
        }
    }
}
