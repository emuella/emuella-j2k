//! How the components of an image are coded: the options that one component
//! may have of its own.

use super::region::Region;
use super::values::{choice, list, power_pair};
use crate::arguments::{Arguments, number, set};
use emuella_j2k_core::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeHtPasses, GeneralEncodeOptions, GeneralEncodeQuantization, GeneralEncodeStep,
};

/// The coding options of a command line, for the whole image or for one
/// component.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CodingOptions {
    levels: Option<u8>,
    code_block: Option<(u8, u8)>,
    style: Option<GeneralEncodeCodeBlockStyle>,
    coder: Option<Coder>,
    ht_passes: Option<GeneralEncodeHtPasses>,
    /// One size for every resolution level, or one for each from the lowest.
    precincts: Option<Vec<(u8, u8)>>,
    guard_bits: Option<u8>,
    quantization: Option<Quantization>,
    pub(super) region: Option<Region>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Coder {
    Classic,
    HighThroughput,
    Mixed,
}

#[derive(Clone, Debug, PartialEq)]
enum Quantization {
    Reversible,
    /// The size of the step of the finest level, in sample values.
    Size(f64),
    Derived(GeneralEncodeStep),
    Expounded(Vec<GeneralEncodeStep>),
}

/// The coding of a component, whose steps `quantization` lends the codec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Resolved {
    pub(super) coding: GeneralEncodeCoding,
    pub(super) guard_bits: Option<u8>,
    /// None for the reversible transform.
    steps: Option<Vec<GeneralEncodeStep>>,
    expounded: bool,
}

impl Resolved {
    pub(super) fn quantization(&self) -> GeneralEncodeQuantization<'_> {
        match self.steps.as_deref() {
            None => GeneralEncodeQuantization::Reversible,
            Some([step]) if !self.expounded => GeneralEncodeQuantization::ScalarDerived(*step),
            Some(steps) => GeneralEncodeQuantization::ScalarExpounded(steps),
        }
    }

    pub(super) fn reversible(&self) -> bool {
        self.steps.is_none()
    }
}

impl CodingOptions {
    /// Take the value of the option `name`, if it is one of these.
    pub(super) fn take(&mut self, name: &str, arguments: &mut Arguments) -> Result<bool, String> {
        let quantization = match name {
            "--levels" => {
                set(&mut self.levels, name, arguments.number(name)?)?;
                return Ok(true);
            }
            "--code-block" => {
                let value = power_pair(&arguments.value(name)?, name)?;
                set(&mut self.code_block, name, value)?;
                return Ok(true);
            }
            "--style" => {
                type Style = GeneralEncodeCodeBlockStyle;
                let value = list(&arguments.value(name)?, |item| {
                    choice(
                        item,
                        name,
                        &[
                            ("bypass", Style::BYPASS),
                            ("reset", Style::RESET_CONTEXTS),
                            ("terminate", Style::TERMINATE_EACH_PASS),
                            ("causal", Style::VERTICALLY_CAUSAL),
                            ("predictable", Style::PREDICTABLE_TERMINATION),
                            ("segmentation", Style::SEGMENTATION_SYMBOLS),
                            ("none", Style::NONE),
                        ],
                    )
                })?;
                let value = value.into_iter().fold(Style::NONE, Style::with);
                set(&mut self.style, name, value)?;
                return Ok(true);
            }
            "--coder" => {
                let choices = [
                    ("classic", Coder::Classic),
                    ("high-throughput", Coder::HighThroughput),
                    ("mixed", Coder::Mixed),
                ];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.coder, name, value)?;
                return Ok(true);
            }
            "--ht-passes" => {
                let choices = [
                    ("cleanup", GeneralEncodeHtPasses::Cleanup),
                    ("refinement", GeneralEncodeHtPasses::Refinement),
                ];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.ht_passes, name, value)?;
                return Ok(true);
            }
            "--precincts" => {
                let value = list(&arguments.value(name)?, |item| power_pair(item, name))?;
                set(&mut self.precincts, name, value)?;
                return Ok(true);
            }
            "--guard-bits" => {
                set(&mut self.guard_bits, name, arguments.number(name)?)?;
                return Ok(true);
            }
            "--roi" | "--roi-mask" => {
                let region = if name == "--roi" {
                    Region::rectangle(name, arguments)?
                } else {
                    Region::Mask(arguments.value(name)?.into())
                };
                if self.region.replace(region).is_some() {
                    return Err("only one of --roi and --roi-mask may be given, once".to_owned());
                }
                return Ok(true);
            }
            "--reversible" => Quantization::Reversible,
            "--step" => Quantization::Size(size(&arguments.value(name)?, name)?),
            "--derived-step" => Quantization::Derived(step(&arguments.value(name)?, name)?),
            "--steps" => {
                let steps = list(&arguments.value(name)?, |item| step(item, name))?;
                Quantization::Expounded(steps)
            }
            _ => return Ok(false),
        };
        if self.quantization.replace(quantization).is_some() {
            return Err(
                "only one of --reversible, --step, --derived-step and --steps may be given, once"
                    .to_owned(),
            );
        }
        Ok(true)
    }

    /// These options where they are given, and those of `image` elsewhere.
    pub(super) fn over(&self, image: &Self) -> Self {
        Self {
            levels: self.levels.or(image.levels),
            code_block: self.code_block.or(image.code_block),
            style: self.style.or(image.style),
            coder: self.coder.or(image.coder),
            ht_passes: self.ht_passes.or(image.ht_passes),
            precincts: self.precincts.clone().or_else(|| image.precincts.clone()),
            guard_bits: self.guard_bits.or(image.guard_bits),
            quantization: self
                .quantization
                .clone()
                .or_else(|| image.quantization.clone()),
            region: self.region.clone().or_else(|| image.region.clone()),
        }
    }

    /// Refuse options here that `coding`, which they had a part in, does not
    /// use.
    pub(super) fn check(&self, coding: &GeneralEncodeCoding) -> Result<(), String> {
        if self.ht_passes.is_some() && coding.block_coder == GeneralEncodeBlockCoder::Classic {
            return Err(
                "--ht-passes requires the high-throughput or mixed coder. For one component, \
                 put --ht-passes after --component N --coder high-throughput or --component N --coder mixed"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// The coding of a component of `bits`, in a file for which
    /// `high_throughput` coding is usual or not.
    pub(super) fn resolve(&self, bits: u8, high_throughput: bool) -> Result<Resolved, String> {
        let mut coding = GeneralEncodeOptions::default().coding();
        if let Some(levels) = self.levels {
            coding = coding.with_decomposition_levels(levels);
        }
        if let Some((width, height)) = self.code_block {
            coding = coding.with_code_block_exponents(width, height);
        }
        if let Some(style) = self.style {
            coding = coding.with_code_block_style(style);
        }
        let passes = self.ht_passes.unwrap_or(GeneralEncodeHtPasses::Cleanup);
        coding = coding.with_block_coder(match self.coder {
            Some(Coder::Classic) => GeneralEncodeBlockCoder::Classic,
            Some(Coder::Mixed) => GeneralEncodeBlockCoder::Mixed(passes),
            None if !high_throughput => GeneralEncodeBlockCoder::Classic,
            _ => GeneralEncodeBlockCoder::HighThroughput(passes),
        });
        let levels = coding.decomposition_levels;
        if let Some(sizes) = &self.precincts {
            let exponents = match sizes.as_slice() {
                [size] => [*size; 33],
                sizes if sizes.len() == usize::from(levels) + 1 && sizes.len() <= 33 => {
                    let mut exponents = coding.precinct_exponents;
                    exponents[..sizes.len()].copy_from_slice(sizes);
                    exponents
                }
                sizes => {
                    return Err(format!(
                        "--precincts takes one size, or {} for {levels} decomposition levels, not {}",
                        u16::from(levels) + 1,
                        sizes.len()
                    ));
                }
            };
            coding = coding.with_precinct_exponents(exponents);
        }
        let (steps, expounded) = match &self.quantization {
            None | Some(Quantization::Reversible) => (None, false),
            Some(Quantization::Size(size)) => {
                let step = GeneralEncodeStep::derived_for_size(*size, bits, levels)
                    .map_err(|error| format!("--step {size}: {error}"))?;
                (Some(vec![step]), false)
            }
            Some(Quantization::Derived(step)) => (Some(vec![*step]), false),
            Some(Quantization::Expounded(steps)) => (Some(steps.clone()), true),
        };
        Ok(Resolved {
            coding,
            guard_bits: self.guard_bits,
            steps,
            expounded,
        })
    }
}

/// A size in sample values: digits with at most one point among them.
fn size(value: &str, name: &str) -> Result<f64, String> {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
        .then(|| value.parse().ok())
        .flatten()
        .ok_or_else(|| format!("{name}: {value:?} is not a decimal number"))
}

/// `EXPONENT:MANTISSA`.
fn step(value: &str, name: &str) -> Result<GeneralEncodeStep, String> {
    let (exponent, mantissa) = value
        .split_once(':')
        .ok_or_else(|| format!("{name}: {value:?} is not an exponent, a colon and a mantissa"))?;
    GeneralEncodeStep::new(number(exponent, name)?, number(mantissa, name)?)
        .map_err(|error| format!("{name}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arguments::Argument;

    fn options(line: &[&str]) -> Result<CodingOptions, String> {
        let mut arguments = Arguments::new(line.iter().map(Into::into).collect());
        let mut options = CodingOptions::default();
        while let Some(argument) = arguments.next()? {
            let Argument::Option(name) = argument else {
                panic!("{argument:?}");
            };
            assert!(options.take(&name, &mut arguments)?, "{name}");
        }
        Ok(options)
    }

    fn resolved(line: &[&str]) -> Resolved {
        options(line).unwrap().resolve(8, false).unwrap()
    }

    #[test]
    fn every_option_reaches_the_coding() {
        type Style = GeneralEncodeCodeBlockStyle;
        let base = GeneralEncodeOptions::default().coding();
        assert_eq!(resolved(&[]).coding, base);
        assert_eq!(
            resolved(&[
                "--levels",
                "1",
                "--code-block=32x16",
                "--style",
                "bypass,reset,terminate,causal,predictable,segmentation",
                "--coder=mixed",
                "--ht-passes",
                "refinement",
                "--precincts=64x128,256x32",
            ])
            .coding,
            base.with_decomposition_levels(1)
                .with_code_block_exponents(5, 4)
                .with_code_block_style(
                    Style::BYPASS
                        .with(Style::RESET_CONTEXTS)
                        .with(Style::TERMINATE_EACH_PASS)
                        .with(Style::VERTICALLY_CAUSAL)
                        .with(Style::PREDICTABLE_TERMINATION)
                        .with(Style::SEGMENTATION_SYMBOLS)
                )
                .with_block_coder(GeneralEncodeBlockCoder::Mixed(
                    GeneralEncodeHtPasses::Refinement
                ))
                .with_precinct_exponents({
                    let mut exponents = base.precinct_exponents;
                    exponents[..2].copy_from_slice(&[(6, 7), (8, 5)]);
                    exponents
                })
        );
        assert_eq!(
            resolved(&["--precincts", "512x256"]).coding,
            base.with_precinct_exponents([(9, 8); 33])
        );
        assert_eq!(resolved(&["--guard-bits", "3"]).guard_bits, Some(3));
        let high = options(&[]).unwrap().resolve(8, true).unwrap();
        assert_eq!(
            high.coding.block_coder,
            GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup)
        );
    }

    #[test]
    fn each_quantisation_is_chosen() {
        use GeneralEncodeQuantization::{Reversible, ScalarDerived, ScalarExpounded};
        let step = |exponent, mantissa| GeneralEncodeStep::new(exponent, mantissa).unwrap();
        assert_eq!(resolved(&["--reversible"]).quantization(), Reversible);
        assert!(resolved(&[]).reversible());
        let sized = resolved(&["--step", "0.5"]);
        assert_eq!(sized.quantization(), ScalarDerived(step(13, 0)));
        assert!(!sized.reversible());
        assert_eq!(
            resolved(&["--step=0.75", "--levels=1"]).quantization(),
            ScalarDerived(step(9, 1024))
        );
        assert_eq!(
            resolved(&["--derived-step", "8:2047"]).quantization(),
            ScalarDerived(step(8, 2047))
        );
        // One step for each sub-band is expounded even when there is one.
        assert_eq!(
            resolved(&["--steps", "8:1", "--levels=0"]).quantization(),
            ScalarExpounded(&[step(8, 1)])
        );
        assert_eq!(
            resolved(&["--steps=8:1,9:2,9:3,10:4", "--levels=1"]).quantization(),
            ScalarExpounded(&[step(8, 1), step(9, 2), step(9, 3), step(10, 4)])
        );
    }

    #[test]
    fn a_component_starts_from_the_coding_of_the_image() {
        let image = options(&["--levels=2", "--step=1", "--precincts=64x64"]).unwrap();
        let component = options(&["--reversible", "--code-block=16x16", "--roi=1,2,3,4"]);
        let component = component.unwrap();
        assert_eq!(
            component.over(&image),
            options(&[
                "--levels=2",
                "--reversible",
                "--precincts=64x64",
                "--code-block=16x16",
                "--roi=1,2,3,4",
            ])
            .unwrap()
        );
        let image = options(&["--roi-mask", "m.pgm"]).unwrap();
        assert_eq!(component.over(&image).region, component.region);
        let none = options(&["--roi", "none"]).unwrap();
        assert_eq!(none.over(&image).region, Some(Region::None));
        assert_eq!(options(&[]).unwrap().over(&image).region, image.region);
    }

    #[test]
    fn values_out_of_place_are_refused() {
        for (line, message) in [
            (&["--levels", "256"][..], "--levels"),
            (&["--levels", "1", "--levels", "1"], "given twice"),
            (&["--code-block", "48x64"], "powers of two"),
            (&["--style", "bypass,"], "is not one of bypass"),
            (&["--coder", "ht"], "is not one of classic"),
            (&["--ht-passes", "all"], "is not one of cleanup"),
            (&["--step", "-1"], "not a decimal"),
            (&["--step", "1.2.3"], "not a decimal"),
            (&["--step", "nan"], "not a decimal"),
            (&["--step", ""], "not a decimal"),
            (&["--derived-step", "8"], "colon"),
            (&["--derived-step", "32:0"], "more than 31"),
            (&["--steps", "8:0,8:2048"], "more than 2047"),
            (&["--reversible", "--step", "1"], "only one of"),
            (&["--step", "1", "--step", "1"], "only one of"),
            (&["--roi", "1,2,3"], "none, or 4 numbers"),
            (&["--roi", "1,2,3,-4"], "whole number"),
            (&["--roi=1,2,3,4", "--roi-mask=m.pgm"], "only one of"),
        ] {
            let error = options(line).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
        for (line, message) in [
            (&["--precincts=64x64,64x64"][..], "or 6 for 5"),
            (&["--precincts=64x64,64x64", "--levels=255"], "or 256"),
            (&["--step", "0"], "no exponent"),
            (&["--step", "999999"], "no exponent"),
        ] {
            let error = options(line).unwrap().resolve(8, false).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
        let passes = options(&["--ht-passes=refinement"]).unwrap();
        let classic = passes.resolve(8, false).unwrap();
        assert!(passes.check(&classic.coding).is_err());
        let high = passes.resolve(8, true).unwrap();
        assert!(passes.check(&high.coding).is_ok());
    }
}
