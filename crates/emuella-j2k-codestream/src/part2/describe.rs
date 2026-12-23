//! Project-authored descriptions of marker segments for inspection.

use alloc::format;
use alloc::string::String;

use super::super::Marker;
use super::segments::{self, *};
use super::{Part2Segment, Part2SegmentDescription};

/// The most values of one list that a description spells out.
const LISTED_VALUES: usize = 8;

pub(super) fn segment(tile_index: Option<u16>, segment: &Part2Segment) -> Part2SegmentDescription {
    Part2SegmentDescription {
        code: segment.marker.code(),
        name: name(segment.marker),
        tile_index,
        description: content(&segment.content),
    }
}

fn name(marker: Marker) -> &'static str {
    match marker {
        Marker::Cod => "COD",
        Marker::Coc => "COC",
        Marker::Qcd => "QCD",
        Marker::Qcc => "QCC",
        Marker::Rgn => "RGN",
        Marker::Poc => "POC",
        segments::DCO => "DCO",
        segments::VMS => "VMS",
        segments::DFS => "DFS",
        segments::ADS => "ADS",
        segments::MCT => "MCT",
        segments::MCC => "MCC",
        segments::NLT => "NLT",
        segments::MCO => "MCO",
        segments::CBD => "CBD",
        segments::ATK => "ATK",
        segments::QPD => "QPD",
        segments::QPC => "QPC",
        segments::RLT => "RLT",
        _ => "unknown",
    }
}

fn content(content: &Part2SegmentContent) -> String {
    match content {
        Part2SegmentContent::CodingStyle(style) => coding_style(style),
        Part2SegmentContent::ProgressionChanges(changes) => {
            let orders = list(changes.iter().map(|change| change.progression));
            format!("{} progression changes: {orders}", changes.len())
        }
        Part2SegmentContent::Quantisation { component, values } => {
            format!("{}: {}", components(*component), quantisation(values))
        }
        Part2SegmentContent::RegionOfInterest(region) => format!(
            "{}: {:?}, shift {}",
            components(region.component),
            region.shape,
            region.shift
        ),
        Part2SegmentContent::DcOffsets(offsets) => format!("DC offsets: {}", elements(offsets)),
        Part2SegmentContent::VisualMasking(masking) => format!(
            "{}: levels from {}, window {}, {} bits retained, alpha {}/128, beta {}/128, code-block boundaries {}",
            components(masking.component),
            masking.minimum_level,
            masking.window_width,
            masking.bits_retained,
            masking.alpha,
            masking.beta,
            if masking.respect_block_boundaries {
                "respected"
            } else {
                "crossed"
            }
        ),
        Part2SegmentContent::DownsamplingStyle { index, sub_levels } => {
            format!("downsampling style {index}: {}", list(sub_levels.iter()))
        }
        Part2SegmentContent::DecompositionStyle {
            index,
            sub_levels,
            structure,
        } => format!(
            "decomposition style {index}: sub-levels {}, structure {}",
            list(sub_levels.iter()),
            list(structure.iter())
        ),
        Part2SegmentContent::Kernel(kernel) => format!(
            "kernel {}: {}, {}, {} lifting steps, {} coefficients",
            kernel.index,
            reversibility(kernel.reversible),
            if kernel.whole_sample_symmetric {
                "whole-sample symmetric"
            } else {
                "arbitrary"
            },
            kernel.steps.len(),
            kernel.coefficients.len()
        ),
        Part2SegmentContent::ComponentBitDepths(depths) => format!(
            "{} reconstructed components: {}",
            depths.len(),
            if depths.windows(2).all(|pair| pair[0] == pair[1]) {
                depths.first().copied().map(depth).unwrap_or_default()
            } else {
                String::from("mixed bit depths")
            }
        ),
        Part2SegmentContent::TransformArray {
            index,
            kind,
            elements: values,
        } => format!(
            "{} array {index}: {}",
            match kind {
                Part2ArrayKind::Dependency => "dependency",
                Part2ArrayKind::Decorrelation => "decorrelation",
                Part2ArrayKind::Offset => "offset",
            },
            elements(values)
        ),
        Part2SegmentContent::ComponentCollections { index, collections } => format!(
            "stage {index} with {} collections: {}",
            collections.len(),
            limited(collections.iter().map(collection), collections.len(),)
        ),
        Part2SegmentContent::ComponentTransformOrder(stages) => {
            format!("{} stages: {}", stages.len(), list(stages.iter()))
        }
        Part2SegmentContent::NonLinearity {
            component,
            depth: output,
            transform,
        } => format!(
            "{}: {}, {} output",
            components(*component),
            match transform {
                Part2NonLinearity::None => String::from("no transform"),
                Part2NonLinearity::Gamma(_) => String::from("gamma"),
                Part2NonLinearity::LookUpTable {
                    precision, values, ..
                } => format!("look-up table of {} {precision}-bit points", values.len()),
                Part2NonLinearity::SignMagnitude =>
                    String::from("binary complement to sign-magnitude"),
            },
            depth(*output)
        ),
        Part2SegmentContent::PrecinctQuantisation(precinct) => format!(
            "{}, resolution level {}, precinct {}: {}",
            components(precinct.component),
            precinct.resolution_level,
            precinct.precinct,
            quantisation(&precinct.values)
        ),
        Part2SegmentContent::PrecinctLengths(Part2PrecinctLengths::Index {
            total_bytes,
            descriptors,
        }) => format!(
            "describes {} further RLT segments, {total_bytes} bytes",
            descriptors.len()
        ),
        Part2SegmentContent::PrecinctLengths(Part2PrecinctLengths::Lengths(lengths)) => {
            format!("{} precinct lengths", lengths.len())
        }
    }
}

fn coding_style(style: &Part2CodingStyle) -> String {
    let mut text = components(style.component);
    let mut add = |part: String| {
        text.push_str(", ");
        text.push_str(&part);
    };
    if let Some(progression) = style.progression {
        add(format!("{progression:?} progression"));
    }
    if let Some(layers) = style.layers {
        add(format!("{layers} layers"));
    }
    match style.component_transform {
        None | Some(Part2ComponentTransform::None) => {}
        Some(Part2ComponentTransform::Part1) => add("Part 1 component transform".into()),
        Some(Part2ComponentTransform::Array) => add("array-based component transform".into()),
        Some(Part2ComponentTransform::Wavelet) => add("wavelet-based component transform".into()),
        Some(Part2ComponentTransform::ArrayAndWavelet) => {
            add("array-based and wavelet-based component transform".into());
        }
    }
    add(match style.decomposition {
        Part2Decomposition::Dyadic(levels) => format!("{levels} dyadic levels"),
        Part2Decomposition::Style(index) => format!("decomposition style {index}"),
    });
    add(wavelet(style.wavelet));
    if let Some(overlap) = style.single_sample_overlap {
        add(format!("single sample overlap field 0x{overlap:04x}"));
    }
    if style.component.is_none() && style.style & 0x18 != 0 {
        add("code-block anchor away from the origin".into());
    }
    if let Some(delay) = style.bypass_delay {
        add(format!(
            "bypass from bit-plane {}",
            super::block_coder::bitplane(delay)
        ));
    }
    text
}

fn collection(collection: &Part2McCollection) -> String {
    let operator = match collection.operator {
        Part2McOperator::Dependency { array, reversible } => {
            format!(
                "{} dependency{}",
                reversibility(reversible),
                array_name(array)
            )
        }
        Part2McOperator::Decorrelation { array, reversible } => format!(
            "{} decorrelation{}",
            reversibility(reversible),
            array_name(array)
        ),
        Part2McOperator::Wavelet {
            wavelet: reference,
            levels,
            origin,
        } => format!("{} with {levels} levels from {origin}", wavelet(reference)),
    };
    format!(
        "{} to {} components, {operator}{}",
        collection.inputs.len(),
        collection.outputs.len(),
        collection
            .offsets
            .map(|index| format!(", offset array {index}"))
            .unwrap_or_default()
    )
}

fn array_name(array: Option<u8>) -> String {
    array.map_or_else(
        || String::from(" without an array"),
        |index| format!(" array {index}"),
    )
}

fn quantisation(values: &Part2Quantisation) -> String {
    format!(
        "{}, {} guard bits, {} values",
        match values.style {
            Part2QuantisationStyle::None => "no quantisation",
            Part2QuantisationStyle::ScalarDerived => "scalar derived",
            Part2QuantisationStyle::ScalarExpounded => "scalar expounded",
            Part2QuantisationStyle::DeadzoneAndStepDerived => "variable deadzone, scalar derived",
            Part2QuantisationStyle::DeadzoneDerived => "one deadzone, scalar expounded",
            Part2QuantisationStyle::DeadzoneExpounded => "variable deadzone, scalar expounded",
            Part2QuantisationStyle::TrellisDerived => "trellis coded, derived",
            Part2QuantisationStyle::TrellisExpounded => "trellis coded, expounded",
        },
        values.guard_bits,
        values.steps.len()
    )
}

fn wavelet(reference: Part2WaveletReference) -> String {
    match reference {
        Part2WaveletReference::Irreversible97 => "9-7 irreversible wavelet".into(),
        Part2WaveletReference::Reversible53 => "5-3 reversible wavelet".into(),
        Part2WaveletReference::Kernel(index) => format!("wavelet kernel {index}"),
    }
}

fn components(component: Option<u16>) -> String {
    component.map_or_else(
        || String::from("all components"),
        |index| format!("component {index}"),
    )
}

fn depth(depth: Part2ComponentDepth) -> String {
    format!(
        "{}-bit {}",
        depth.bits_per_sample,
        if depth.signed { "signed" } else { "unsigned" }
    )
}

fn reversibility(reversible: bool) -> &'static str {
    if reversible {
        "reversible"
    } else {
        "irreversible"
    }
}

fn elements(elements: &Part2Elements) -> String {
    format!(
        "{} {} values",
        elements.len(),
        match elements {
            Part2Elements::U8(_) => "8-bit unsigned",
            Part2Elements::I8(_) => "8-bit signed",
            Part2Elements::I16(_) => "16-bit signed",
            Part2Elements::I32(_) => "32-bit signed",
            Part2Elements::F32(_) => "32-bit floating-point",
            Part2Elements::F64(_) => "64-bit floating-point",
            Part2Elements::F128(_) => "128-bit floating-point",
        }
    )
}

fn list(values: impl ExactSizeIterator<Item: core::fmt::Debug>) -> String {
    let len = values.len();
    limited(values.map(|value| format!("{value:?}")), len)
}

fn limited(values: impl Iterator<Item = String>, len: usize) -> String {
    let mut text = String::new();
    for (index, value) in values.take(LISTED_VALUES).enumerate() {
        if index != 0 {
            text.push_str("; ");
        }
        text.push_str(&value);
    }
    if len > LISTED_VALUES {
        text.push_str("; ...");
    }
    text
}
