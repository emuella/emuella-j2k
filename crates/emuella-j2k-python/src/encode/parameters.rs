//! How Python spells the parameters of the general encoder.

use emuella_j2k_core::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeCoding,
    GeneralEncodeComment, GeneralEncodeFrameRate, GeneralEncodeHtPasses, GeneralEncodeLayers,
    GeneralEncodePacketHeaders, GeneralEncodeProfile, GeneralEncodeQuantization, GeneralEncodeStep,
    GeneralEncodeTileParts, GeneralEncodeVolume, ProgressionOrder,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyString};

use super::part2::{real, whole};
use crate::general::invalid;

/// `value` as a `T`, or a refusal that says what of `parameter` it is.
pub(crate) fn as_type<'py, T>(parameter: &str, what: &str, value: &Bound<'py, PyAny>) -> PyResult<T>
where
    T: for<'a> FromPyObject<'a, 'py>,
{
    value.extract::<T>().map_err(|error| {
        let error: PyErr = error.into();
        let kind = error.get_type(value.py());
        // Not of another class, such as one whose number is too large.
        if !kind.is(value.py().get_type::<PyTypeError>())
            && !kind.is(value.py().get_type::<PyValueError>())
        {
            return error;
        }
        let message = format!("`{parameter}`: {what}: {}", error.value(value.py()));
        PyErr::from_type(kind, message)
    })
}

pub(crate) fn refused(parameter: &str, message: &str) -> PyErr {
    invalid(&format!("invalid parameter `{parameter}`: {message}"))
}

/// The value that `name` stands for, or a refusal that lists the names.
pub(crate) fn choice<T: Copy>(parameter: &str, name: &str, choices: &[(&str, T)]) -> PyResult<T> {
    choices
        .iter()
        .find(|(choice, _)| *choice == name)
        .map(|(_, value)| *value)
        .ok_or_else(|| {
            let names: Vec<_> = choices
                .iter()
                .map(|(choice, _)| format!("'{choice}'"))
                .collect();
            invalid(&format!(
                "invalid parameter `{parameter}`: '{name}' is not one of {}",
                names.join(", ")
            ))
        })
}

pub(super) fn progression(name: &str) -> PyResult<ProgressionOrder> {
    choice(
        "progression",
        name,
        &[
            ("LRCP", ProgressionOrder::Lrcp),
            ("RLCP", ProgressionOrder::Rlcp),
            ("RPCL", ProgressionOrder::Rpcl),
            ("PCRL", ProgressionOrder::Pcrl),
            ("CPRL", ProgressionOrder::Cprl),
        ],
    )
}

pub(super) fn tile_parts(name: &str) -> PyResult<GeneralEncodeTileParts> {
    choice(
        "tile_parts",
        name,
        &[
            ("single", GeneralEncodeTileParts::Single),
            ("by_resolution", GeneralEncodeTileParts::ByResolution),
            ("by_component", GeneralEncodeTileParts::ByComponent),
        ],
    )
}

/// A profile and its frame rate: how many frames there are in how many seconds.
pub(super) fn profile(
    (name, (frames, seconds)): (String, (u32, u32)),
) -> PyResult<GeneralEncodeProfile> {
    let rate = GeneralEncodeFrameRate::new(frames, seconds);
    choice(
        "profile",
        &name,
        &[
            ("cinema_2k", GeneralEncodeProfile::Cinema2k(rate)),
            ("cinema_4k", GeneralEncodeProfile::Cinema4k(rate)),
        ],
    )
}

pub(super) fn packet_headers(name: &str) -> PyResult<GeneralEncodePacketHeaders> {
    choice(
        "packet_headers",
        name,
        &[
            ("bit_stream", GeneralEncodePacketHeaders::BitStream),
            ("main_header", GeneralEncodePacketHeaders::MainHeader),
            (
                "tile_part_headers",
                GeneralEncodePacketHeaders::TilePartHeaders,
            ),
        ],
    )
}

/// The base-2 logarithms of a width and height.
fn exponents(parameter: &str, (width, height): (u32, u32)) -> PyResult<(u8, u8)> {
    let exponent = |side: u32| {
        side.is_power_of_two()
            .then(|| side.trailing_zeros() as u8)
            .ok_or_else(|| {
                invalid(&format!(
                    "invalid parameter `{parameter}`: {side} is not a power of two"
                ))
            })
    };
    Ok((exponent(width)?, exponent(height)?))
}

/// How to divide a component's samples into code-blocks and code those: for a
/// whole image in an `Encoder`, or for one `Component`.
#[pyclass(frozen, from_py_object, module = "emuella_j2k")]
#[derive(Clone, Default)]
pub(super) struct Coding(pub(super) GeneralEncodeCoding);

#[pymethods]
impl Coding {
    /// `precincts` has the width and height for each resolution level from the
    /// lowest, or one pair for them all.
    #[new]
    #[pyo3(signature = (*, decomposition_levels=5, code_block_size=(64, 64),
        code_block_style=Vec::new(), block_coder="classic", ht_passes=None, precincts=None))]
    fn new(
        decomposition_levels: u8,
        code_block_size: (u32, u32),
        code_block_style: Vec<String>,
        block_coder: &str,
        ht_passes: Option<&str>,
        precincts: Option<Vec<(u32, u32)>>,
    ) -> PyResult<Self> {
        let (width, height) = exponents("code_block_size", code_block_size)?;
        let mut coding = GeneralEncodeCoding::default()
            .with_decomposition_levels(decomposition_levels)
            .with_code_block_exponents(width, height)
            .with_code_block_style(style(&code_block_style)?)
            .with_block_coder(coder(block_coder, ht_passes)?);
        if let Some(precincts) = precincts {
            let mut all = coding.precinct_exponents;
            match precincts.as_slice() {
                [precinct] => all.fill(exponents("precincts", *precinct)?),
                precincts
                    if precincts.len() == usize::from(decomposition_levels) + 1
                        && precincts.len() <= all.len() =>
                {
                    for (exponent, precinct) in all.iter_mut().zip(precincts) {
                        *exponent = exponents("precincts", *precinct)?;
                    }
                }
                _ => {
                    return Err(invalid(
                        "invalid parameter `precincts`: give one size, or one for each of the \
                         `decomposition_levels` + 1 resolution levels",
                    ));
                }
            }
            coding = coding.with_precinct_exponents(all);
        }
        Ok(Self(coding))
    }
}

fn style(names: &[String]) -> PyResult<GeneralEncodeCodeBlockStyle> {
    let mut style = GeneralEncodeCodeBlockStyle::NONE;
    for name in names {
        style = style.with(choice(
            "code_block_style",
            name,
            &[
                ("bypass", GeneralEncodeCodeBlockStyle::BYPASS),
                (
                    "reset_contexts",
                    GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
                ),
                (
                    "terminate_each_pass",
                    GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
                ),
                (
                    "vertically_causal",
                    GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
                ),
                (
                    "predictable_termination",
                    GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
                ),
                (
                    "segmentation_symbols",
                    GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
                ),
            ],
        )?);
    }
    Ok(style)
}

fn coder(name: &str, passes: Option<&str>) -> PyResult<GeneralEncodeBlockCoder> {
    let chosen = passes
        .map(|name| {
            choice(
                "ht_passes",
                name,
                &[
                    ("cleanup", GeneralEncodeHtPasses::Cleanup),
                    ("refinement", GeneralEncodeHtPasses::Refinement),
                ],
            )
        })
        .transpose()?;
    let passes = chosen.unwrap_or_default();
    let coder = choice(
        "block_coder",
        name,
        &[
            ("classic", GeneralEncodeBlockCoder::Classic),
            (
                "high_throughput",
                GeneralEncodeBlockCoder::HighThroughput(passes),
            ),
            ("mixed", GeneralEncodeBlockCoder::Mixed(passes)),
        ],
    )?;
    if chosen.is_some() && coder == GeneralEncodeBlockCoder::Classic {
        return Err(invalid(
            "invalid parameter `ht_passes`: classic code-blocks have no HT passes",
        ));
    }
    Ok(coder)
}

/// `"reversible"`, one `(exponent, mantissa)` pair, or a pair for each
/// sub-band.
#[derive(FromPyObject)]
pub(super) enum QuantizationArgument {
    Name(String),
    Derived(i64, i64),
    Expounded(Vec<(i64, i64)>),
}

pub(super) enum Quantization {
    Reversible,
    Derived(GeneralEncodeStep),
    Expounded(Vec<GeneralEncodeStep>),
}

impl Quantization {
    pub(super) fn new(argument: QuantizationArgument) -> PyResult<Self> {
        Ok(match argument {
            QuantizationArgument::Name(name) => {
                choice("quantization", &name, &[("reversible", ())])?;
                Self::Reversible
            }
            QuantizationArgument::Derived(exponent, mantissa) => {
                Self::Derived(step((exponent, mantissa))?)
            }
            QuantizationArgument::Expounded(steps) => {
                Self::Expounded(steps.into_iter().map(step).collect::<PyResult<_>>()?)
            }
        })
    }

    pub(super) fn describe(&self) -> GeneralEncodeQuantization<'_> {
        match self {
            Self::Reversible => GeneralEncodeQuantization::Reversible,
            Self::Derived(step) => GeneralEncodeQuantization::ScalarDerived(*step),
            Self::Expounded(steps) => GeneralEncodeQuantization::ScalarExpounded(steps),
        }
    }
}

fn step((exponent, mantissa): (i64, i64)) -> PyResult<GeneralEncodeStep> {
    u8::try_from(exponent)
        .ok()
        .zip(u16::try_from(mantissa).ok())
        .and_then(|(exponent, mantissa)| GeneralEncodeStep::new(exponent, mantissa).ok())
        .ok_or_else(|| {
            invalid(
                "invalid parameter `quantization`: a step has an exponent of 0 to 31 and a \
                 mantissa of 0 to 2047",
            )
        })
}

/// The `(exponent, mantissa)` from which the steps of every sub-band derive,
/// for an `Encoder` or `Component` as its `quantization`, that is nearest to
/// `size` in sample values.
///
/// `size` is that of the finest level before the gain of its sub-bands, which
/// multiplies it by 2 or 4, and each coarser level has half the size of the one
/// before. An error of that size then counts for about as much in the image from
/// any sub-band. Without decomposition, `size` is that of LL. The step that is
/// returned, and written, is that of LL.
///
/// `bits_per_sample` is the precision of the component, or what a point
/// transform makes of it, or with component stages what `component_depths`
/// gives. A size that no exponent of 0 to 31 gives to every level, or that is
/// not a number above zero, raises `InvalidArgumentError`.
#[pyfunction]
pub(super) fn derived_step_for_size(
    size: &Bound<'_, PyAny>,
    bits_per_sample: &Bound<'_, PyAny>,
    decomposition_levels: &Bound<'_, PyAny>,
) -> PyResult<(u8, u16)> {
    let number = real("size", size)?;
    let bits = whole("bits_per_sample", bits_per_sample)?;
    let levels = whole("decomposition_levels", decomposition_levels)?;
    let step = GeneralEncodeStep::derived_for_size(number, bits, levels)
        .map_err(|error| refused("size", &format!("{number}: {error}")))?;
    Ok((step.exponent(), step.mantissa()))
}

/// The packets of a range of resolution levels, components and quality
/// layers, in one progression, less those that an earlier volume has placed.
#[pyclass(frozen, from_py_object, module = "emuella_j2k")]
#[derive(Clone)]
pub(super) struct ProgressionVolume(pub(super) GeneralEncodeVolume);

#[pymethods]
impl ProgressionVolume {
    /// `resolutions` and `components` are ranges `(first, end)` that leave
    /// `end` out, as `end_layer` does; `None` is every one.
    #[new]
    #[pyo3(signature = (progression, *, resolutions=None, components=None, end_layer=None))]
    fn new(
        progression: &str,
        resolutions: Option<(u8, u8)>,
        components: Option<(u16, u16)>,
        end_layer: Option<u16>,
    ) -> PyResult<Self> {
        let mut volume = GeneralEncodeVolume::new(self::progression(progression)?);
        if let Some((first, end)) = resolutions {
            volume = volume.with_resolutions(first, end);
        }
        if let Some((first, end)) = components {
            volume = volume.with_components(first, end);
        }
        if let Some(end) = end_layer {
            volume = volume.with_end_layer(end);
        }
        Ok(Self(volume))
    }
}

/// A comment for the main header: `str` for text, `bytes` for binary data.
pub(super) enum Comment {
    Binary(PyBackedBytes),
    Latin(PyBackedBytes),
}

impl Comment {
    pub(super) fn new(comment: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(data) = comment.cast::<PyBytes>() {
            return Ok(Self::Binary(data.clone().into()));
        }
        let Ok(text) = comment.cast::<PyString>() else {
            return Err(PyTypeError::new_err("a comment is a str or bytes"));
        };
        text.call_method1("encode", ("iso8859-15",))
            .map_err(|_| {
                invalid(
                    "invalid parameter `comments`: a character of the text is not in \
                     ISO/IEC 8859-15",
                )
            })?
            .extract()
            .map(Self::Latin)
            .map_err(Into::into)
    }

    pub(super) fn describe(&self) -> GeneralEncodeComment<'_> {
        match self {
            Self::Binary(data) => GeneralEncodeComment::Binary(data),
            Self::Latin(text) => GeneralEncodeComment::Latin(text),
        }
    }
}

/// The quality layers: one, or a kind of number and one number a layer, with
/// `None` for every coding pass.
pub(super) enum Layers {
    One,
    Passes(Vec<u8>),
    Bytes(Vec<u64>),
    MillibitsPerSample(Vec<u32>),
    PsnrMillidecibels(Vec<u32>),
}

impl Layers {
    pub(super) fn new(layers: Option<(String, Vec<Option<u64>>)>) -> PyResult<Self> {
        let Some((kind, numbers)) = layers else {
            return Ok(Self::One);
        };
        match kind.as_str() {
            "passes" => targets(numbers, Some(u8::MAX)).map(Self::Passes),
            "bytes" => targets(numbers, Some(u64::MAX)).map(Self::Bytes),
            "millibits_per_sample" => targets(numbers, None).map(Self::MillibitsPerSample),
            "psnr_millidecibels" => targets(numbers, Some(u32::MAX)).map(Self::PsnrMillidecibels),
            _ => Err(invalid(&format!(
                "invalid parameter `layers`: '{kind}' is not one of 'passes', 'bytes', \
                 'millibits_per_sample', 'psnr_millidecibels'"
            ))),
        }
    }

    pub(super) fn describe(&self) -> GeneralEncodeLayers<'_> {
        match self {
            Self::One => GeneralEncodeLayers::One,
            Self::Passes(passes) => GeneralEncodeLayers::Passes(passes),
            Self::Bytes(bytes) => GeneralEncodeLayers::Bytes(bytes),
            Self::MillibitsPerSample(rates) => GeneralEncodeLayers::MillibitsPerSample(rates),
            Self::PsnrMillidecibels(ratios) => GeneralEncodeLayers::PsnrMillidecibels(ratios),
        }
    }
}

/// The numbers as the facade takes them, with `every_pass` for `None`.
fn targets<T: Copy + TryFrom<u64>>(
    numbers: Vec<Option<u64>>,
    every_pass: Option<T>,
) -> PyResult<Vec<T>> {
    numbers
        .into_iter()
        .map(|number| match number {
            Some(number) => T::try_from(number).map_err(|_| {
                invalid(&format!(
                    "invalid parameter `layers`: {number} is too large a number for a layer"
                ))
            }),
            None => every_pass.ok_or_else(|| {
                invalid(
                    "invalid parameter `layers`: layers of a rate need a number each; \
                     'bytes' takes None for every coding pass",
                )
            }),
        })
        .collect()
}
