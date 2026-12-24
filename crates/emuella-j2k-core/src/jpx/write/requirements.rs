//! The Reader Requirements box of a file (M.6, pages 168 to 174, and M.11.1,
//! pages 182 to 185): one subexpression for each feature that the contents
//! need, and one for each choice between ways to know a colour.

use super::codestream::Coded;
use super::refuse;
use crate::jpx::composition::drawings;
use crate::jpx::layer::check::Shape;
use crate::*;
use alloc::collections::{BTreeMap, BTreeSet};
use core::cmp::Ordering;

/// Instructions whose layers are looked for. When there are more, the picture
/// is taken to scale one.
const INSTRUCTIONS: u64 = 1 << 20;

/// The features that a file needs.
#[derive(Default)]
struct Features {
    /// To display it.
    display: BTreeSet<u16>,
    /// To understand it, beside those.
    understand: BTreeSet<u16>,
    /// One of each of these, to display it.
    choices: BTreeSet<BTreeSet<u16>>,
}

impl Features {
    /// Those of a codestream, which is `displayed` when a layer is of it.
    fn of_codestream(&mut self, displayed: bool) -> &mut BTreeSet<u16> {
        if displayed {
            &mut self.display
        } else {
            &mut self.understand
        }
    }
}

/// The features that `file`, the outline of a file of `coded` that is as
/// `contents` describes, needs.
pub(super) fn requirements(
    file: &JpxFile<'_>,
    coded: &[Coded],
    contents: &JpxContents<'_>,
    layers: &BTreeMap<usize, Shape>,
) -> Result<JpxRequirements> {
    let mut features = Features::default();
    let mut displayed = BTreeSet::new();
    for &layer in layers.keys() {
        displayed
            .extend(container::jpx::layer_codestreams(file, layer).map_err(crate::jpx::map_error)?);
    }
    for (codestream, one) in coded.iter().enumerate() {
        let needed = features.of_codestream(displayed.contains(&codestream));
        needed.extend(&one.features);
    }
    if file.layer_count() > 1 {
        features.display.insert(2);
    }
    fragments(contents, &displayed, &mut features)?;
    for &layer in layers.keys() {
        layer_features(file, layer, &mut features)?;
    }
    composition(file, layers, &mut features)?;
    metadata(file, contents, &mut features)?;
    vendors(file, layers, contents)?;
    expression(features, &contents.vendor_features)
}

/// 13 for a codestream whose pieces are in order in the file, and 14 for one
/// whose pieces are not. Layers are of those that are `displayed`.
fn fragments(
    contents: &JpxContents<'_>,
    displayed: &BTreeSet<usize>,
    features: &mut Features,
) -> Result<()> {
    let all = super::boxes::all_codestreams(contents).map_err(super::map_write_error)?;
    let mut last = BTreeMap::new();
    let mut mixed = BTreeSet::new();
    for &(codestream, piece) in &contents.piece_order {
        if last
            .insert(codestream, piece)
            .is_some_and(|before| before > piece)
        {
            mixed.insert(codestream);
        }
    }
    for (codestream, source) in all.iter().enumerate() {
        if !source.pieces.is_empty() {
            let feature = if mixed.contains(&codestream) { 14 } else { 13 };
            let needed = features.of_codestream(displayed.contains(&codestream));
            needed.insert(feature);
        }
    }
    Ok(())
}

/// What layer `layer` needs.
fn layer_features(file: &JpxFile<'_>, layer: usize, features: &mut Features) -> Result<()> {
    let unknown = || J2kError::InternalInvariant {
        message: "a layer has what no feature is known for".into(),
    };
    if let Some(registration) = file.registration(layer) {
        if registration.codestreams.len() > 1 {
            features.display.insert(21);
        }
        let grid = (registration.grid.0, registration.grid.1);
        let scaled = registration
            .codestreams
            .iter()
            .any(|one| (u16::from(one.resolution.0), u16::from(one.resolution.1)) != grid);
        if scaled {
            features.display.insert(32);
        }
    }
    match file.opacity(layer) {
        Some(JpxOpacity::LastChannel) => {
            features.display.insert(9);
        }
        Some(JpxOpacity::PremultipliedLastChannel) => {
            features.display.insert(10);
        }
        Some(JpxOpacity::ChromaKey { .. }) => {
            features.display.insert(11);
        }
        Some(_) => return Err(unknown()),
        None => {
            let definitions = file.channel_definitions(layer).unwrap_or_default();
            for one in definitions {
                match one.kind {
                    1 => features.display.insert(9),
                    2 => features.display.insert(10),
                    _ => false,
                };
            }
        }
    }
    for one in file.pixel_formats(layer).unwrap_or_default() {
        match one.format {
            JpxChannelFormat::Integer => false,
            JpxChannelFormat::FixedPoint { .. } => features.display.insert(80),
            JpxChannelFormat::FloatingPoint { .. } => features.display.insert(81),
            JpxChannelFormat::Mantissa | JpxChannelFormat::Exponent => features.display.insert(82),
            _ => return Err(unknown()),
        };
    }
    let square = |grid: &container::GridResolution| {
        ratio(
            (
                grid.vertical_numerator,
                grid.vertical_denominator,
                grid.vertical_exponent,
            ),
            (
                grid.horizontal_numerator,
                grid.horizontal_denominator,
                grid.horizontal_exponent,
            ),
        ) == Ordering::Equal
    };
    if let Some(resolution) = file.resolution(layer) {
        let grids = [resolution.capture, resolution.default_display];
        if !grids.iter().flatten().all(square) {
            features.display.insert(62);
        }
    }

    // One of the ways to know the colour is enough to display it.
    let colors = file.color_specifications(layer);
    let codes = colors.iter().map(|color| color_feature(&color.method));
    let known: BTreeSet<_> = codes.clone().flatten().flatten().collect();
    features.understand.extend(&known);
    let without = codes.flatten().any(|code| code.is_none());
    if !without && !known.is_empty() {
        features.choices.insert(known);
    }
    Ok(())
}

/// How a decimal number compares with another, each a numerator, a denominator
/// and an exponent of ten.
fn ratio(one: (u16, u16, i8), other: (u16, u16, i8)) -> Ordering {
    let mut left = u128::from(one.0) * u128::from(other.1);
    let mut right = u128::from(other.0) * u128::from(one.1);
    let steps = i32::from(one.2) - i32::from(other.2);
    let greater = if steps > 0 { &mut left } else { &mut right };
    // Beyond ten steps, 32 bits on the other side are less.
    *greater *= 10_u128.pow(steps.unsigned_abs().min(11));
    left.cmp(&right)
}

/// The feature that a reader needs for `method`: `Some(None)` when every reader
/// of JP2 files has it, and `None` when Table M.14 has no feature for it.
fn color_feature(method: &JpxColorMethod<'_>) -> Option<Option<u16>> {
    Some(Some(match method {
        JpxColorMethod::RestrictedIcc(_) => return Some(None),
        JpxColorMethod::AnyIcc(_) => 44,
        JpxColorMethod::Enumerated { space, parameters } => match space {
            0 => 47,
            1 => 49,
            3 => 50,
            4 => 51,
            9 => 52,
            11 => 54,
            12 => 55,
            13 => 53,
            14 => 56 + u16::from(!parameters.is_empty()),
            15 => 48,
            16..=18 => return Some(None),
            19 => 58 + u16::from(!parameters.is_empty()),
            20 => 60,
            21 => 61,
            22 => 73,
            23 => 74,
            24 => 71,
            25 => 83,
            26 => 85,
            _ => return None,
        },
        _ => return None,
    }))
}

/// What the Composition box and the instructions of the extensions need.
fn composition(
    file: &JpxFile<'_>,
    layers: &BTreeMap<usize, Shape>,
    features: &mut Features,
) -> Result<()> {
    let Some(composition) = &file.composition else {
        return Ok(());
    };
    if file.layer_count() > 1 {
        features.display.insert(17);
        // The layers have no colour in common.
        let mut common: Option<Vec<&JpxColorMethod<'_>>> = None;
        for &layer in layers.keys() {
            let methods = file
                .color_specifications(layer)
                .iter()
                .map(|one| &one.method);
            match &mut common {
                None => common = Some(methods.collect()),
                Some(common) => {
                    let methods: Vec<_> = methods.collect();
                    common.retain(|method| methods.contains(method));
                }
            }
        }
        if common.is_some_and(|common| common.is_empty()) {
            features.display.insert(23);
        }
    }

    let groups = file
        .extensions
        .iter()
        .flat_map(|extension| &extension.groups);
    let sets = composition
        .instruction_sets
        .iter()
        .chain(groups.flat_map(|group| &group.instruction_sets));
    let mut animated = file.extensions.iter().any(|one| one.start.is_some());
    for instruction in sets.flat_map(JpxInstructionSet::instructions) {
        animated |= instruction.life != Some(0);
        if instruction.next_use != 0 {
            features.display.insert(28);
        }
        if !instruction.persist {
            features.display.insert(30);
        }
    }
    if animated {
        features.display.insert(25);
    }

    let mut scaled = false;
    let mut first = true;
    let complete = drawings(file, INSTRUCTIONS, &mut |instruction, layer| {
        // Only a file with registrations gets past the first step: there, an
        // extension without codestreams of its own has the same layers in each
        // repetition, and only the first was looked at. In any other file each
        // layer has a codestream of its own, and all were.
        let shape = layers.get(&layer).or_else(|| {
            let extension = file.extensions.iter().rev();
            let extension = extension
                .filter(|one| !one.layer_headers.is_empty())
                .find(|one| one.first_layer <= layer)?;
            let within = (layer - extension.first_layer) % extension.layer_headers.len();
            layers.get(&(extension.first_layer + within))
        });
        let whole = shape.map_or((0, 0), |shape| (shape.width, shape.height));
        let area = instruction.crop.map_or(whole, |crop| {
            (u64::from(crop.width), u64::from(crop.height))
        });
        let turned = if instruction.rotation.quarter_turns % 2 == 1 {
            (area.1, area.0)
        } else {
            area
        };
        let size = instruction
            .size
            .map_or(turned, |(width, height)| (width.into(), height.into()));
        scaled |= size != turned;
        if core::mem::take(&mut first) && animated {
            let covers = instruction.offset == (0, 0)
                && size.0 >= composition.width.into()
                && size.1 >= composition.height.into();
            if !covers {
                features.display.insert(26);
            }
        }
    })?;
    if scaled || !complete {
        features.display.insert(33);
    }
    Ok(())
}

/// What the metadata boxes are, to understand the file, and what the caller
/// says that they are.
fn metadata(file: &JpxFile<'_>, contents: &JpxContents<'_>, features: &mut Features) -> Result<()> {
    for one in &file.metadata {
        let feature = match (&one.box_type, &one.contents) {
            (b"roid", _) => 34,
            (b"jp2i", _) => 35,
            (b"chck", JpxMetadata::Contents(contents))
                if matches!(contents.first(), Some(0 | 1)) =>
            {
                40
            }
            (b"chck", _) => 39,
            (b"drep", _) => 41,
            _ => continue,
        };
        features.understand.insert(feature);
    }
    for &feature in &contents.stated_features {
        let xml = |one: &JpxMetadataBox<'_>| one.box_type == *b"xml ";
        let there = match feature {
            36..=38 => !file.metadata.is_empty(),
            67 => file.metadata.iter().any(xml),
            _ => {
                return refuse(
                    "stated_features",
                    "a feature that the caller states is 36, 37, 38 or 67",
                );
            }
        };
        if !there {
            return refuse(
                "stated_features",
                "a feature of metadata is stated when the file has some, and feature 67 when it \
                 has an XML box",
            );
        }
        features.understand.insert(feature);
    }
    Ok(())
}

/// A colour that a vendor defines needs a feature that a vendor defines, and to
/// display the layer when there is no other colour (M.11.7.3.3, page 198).
fn vendors(
    file: &JpxFile<'_>,
    layers: &BTreeMap<usize, Shape>,
    contents: &JpxContents<'_>,
) -> Result<()> {
    let vendor =
        |color: &JpxColorSpecification<'_>| matches!(color.method, JpxColorMethod::Vendor { .. });
    for &layer in layers.keys() {
        let colors = file.color_specifications(layer);
        let mut features = contents.vendor_features.iter();
        if colors.iter().any(vendor)
            && !features.any(|feature| feature.display || !colors.iter().all(vendor))
        {
            return refuse(
                "vendor_features",
                "a layer whose colour a vendor defines needs a feature of the vendor, which is \
                 for its display when it has no other colour",
            );
        }
    }
    let mut ids: Vec<_> = contents.vendor_features.iter().map(|one| one.id).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return refuse("vendor_features", "each feature of a vendor is given once");
    }
    Ok(())
}

/// The masks that state `features` and `vendors`. The first subexpression has
/// the most significant bit of each mask.
fn expression(features: Features, vendors: &[JpxVendorFeature]) -> Result<JpxRequirements> {
    let Features {
        mut display,
        understand,
        choices,
    } = features;
    // No choice, or one between ways of which one is there in any case.
    let choices: Vec<_> = choices
        .into_iter()
        .filter(|choice| {
            let first = choice.first().filter(|_| choice.len() == 1);
            if let Some(&only) = first {
                display.insert(only);
            }
            first.is_none()
        })
        .collect();
    let choices: Vec<_> = choices
        .into_iter()
        .filter(|choice| choice.is_disjoint(&display))
        .collect();
    let all: Vec<_> = display.union(&understand).copied().collect();
    let count = all.len() + choices.len() + vendors.len();
    if count > 64 {
        return refuse(
            "vendor_features",
            "a file needs 64 features and choices between them at most",
        );
    }
    let bits = [8, 16, 32]
        .into_iter()
        .find(|bits| count <= *bits)
        .unwrap_or(64);
    let bit = |position: usize| 1_u64 << (bits - 1 - position);
    let (mut fully_understand, mut displayed) = (0, 0);
    let mut standard = Vec::new();
    for (position, &feature) in all.iter().enumerate() {
        fully_understand |= bit(position);
        if display.contains(&feature) {
            displayed |= bit(position);
        }
        let mut mask = bit(position);
        for (index, choice) in choices.iter().enumerate() {
            if choice.contains(&feature) {
                mask |= bit(all.len() + index);
            }
        }
        standard.push(JpxRequirement::new(feature, mask));
    }
    for index in 0..choices.len() {
        displayed |= bit(all.len() + index);
    }
    let mut vendor = Vec::new();
    for (index, one) in vendors.iter().enumerate() {
        let mask = bit(all.len() + choices.len() + index);
        fully_understand |= mask;
        if one.display {
            displayed |= mask;
        }
        vendor.push(JpxVendorRequirement::new(one.id, mask));
    }
    Ok(JpxRequirements::new(
        fully_understand,
        displayed,
        standard,
        vendor,
    ))
}
