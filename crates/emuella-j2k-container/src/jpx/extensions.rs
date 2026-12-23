//! Compositing Layer Extensions boxes: headers of codestreams and compositing
//! layers that repeat, and the instructions of further presentation threads
//! (M.5.2.4, page 165, and M.11.21 and M.11.22, pages 222 to 225).
//!
//! A box is kept as it is in the file, and not once for each repetition, which
//! a few bytes can state billions of. What a number means is worked out when it
//! is asked for.

use super::boxes_in_file::{Item, Reader};
use super::composition::instruction_set;
use super::{
    CODESTREAM_HEADER, FREE, INSTRUCTION_SET, JpxCodestreamHeader, JpxEntity, JpxFile,
    JpxInstructionSet, JpxLayerHeader, JpxMetadata, JpxMetadataPlace, JpxRule, LAYER_EXTENSIONS,
    LAYER_EXTENSIONS_INFO, LAYER_HEADER, Result, codestream_header, layer_header, metadata,
};
use crate::ContainerError;
use alloc::format;
use alloc::vec::Vec;
use core::ops::Range;

/// A Compositing Layer Extensions box (M.11.21, pages 222 to 225).
///
/// All of its headers are repeated [`Self::repetitions`] times. In repetition
/// *r*, from 0, codestream header *c* is that of codestream
/// `first_codestream + r * codestream_headers.len() + c`, and layer header *n*
/// that of layer `first_layer + r * layer_headers.len() + n`. The methods of
/// [`JpxFile`] take those numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxLayerExtension<'a> {
    /// How many times the headers are there. The last box of a file can leave
    /// this to the number of codestreams, and then this is what they make it.
    pub repetitions: u32,
    /// The Codestream Header boxes.
    pub codestream_headers: Vec<JpxCodestreamHeader<'a>>,
    /// The Compositing Layer Header boxes of all groups.
    pub layer_headers: Vec<JpxLayerHeader<'a>>,
    /// The compositing groups. There is one at least, and each but the last has
    /// instructions.
    pub groups: Vec<JpxCompositingGroup<'a>>,
    /// The number of [`Self::groups`], the first ones, that have instructions.
    /// Each makes a presentation thread.
    pub threads: usize,
    /// The number of pictures that each thread adds, or `None` when the box
    /// does not say.
    pub frames: Option<u32>,
    /// When the first picture of each thread is to be shown, in milliseconds
    /// from the first picture of the Composition box. `None` when there is no
    /// thread.
    pub start: Option<u32>,
    /// The number of the first codestream that has a header here.
    pub first_codestream: usize,
    /// The number of the first layer that has a header here.
    pub first_layer: usize,
}

/// Compositing layers, and the instructions for them alone.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxCompositingGroup<'a> {
    /// Which of [`JpxLayerExtension::layer_headers`] are of this group. One at
    /// least is.
    pub layer_headers: Range<usize>,
    /// The Instruction Set boxes, in order. They have the layers of the group
    /// of the first repetition, then those of the second, and so on.
    pub instruction_sets: Vec<JpxInstructionSet<'a>>,
}

impl JpxLayerExtension<'_> {
    /// The repetition and the header, among `count` that are repeated from
    /// `first` on, of the codestream or layer `index`.
    fn place(&self, index: usize, first: usize, count: usize) -> Option<(usize, usize)> {
        let position = index.checked_sub(first)?;
        let repetition = position.checked_div(count)?;
        let there = (repetition as u64) < u64::from(self.repetitions);
        there.then_some((repetition, position % count))
    }

    /// `number`, which a box in this one has for a codestream or a layer, in
    /// repetition `repetition` (Cmap and Lmap, page 224). `top` are those of
    /// the top level of the file, `first` is the first one here and `count` are
    /// repeated.
    fn mapped(number: u64, top: usize, first: usize, count: usize, repetition: u32) -> u64 {
        if number < top as u64 {
            return number;
        }
        let shift = (first.saturating_sub(top) as u64)
            .saturating_add(u64::from(repetition).saturating_mul(count as u64));
        number.saturating_add(shift)
    }
}

impl<'a> JpxFile<'a> {
    /// The number of compositing layers, those of Compositing Layer Extensions
    /// boxes included. [`Self::layers`] are the first of them.
    #[must_use]
    pub fn layer_count(&self) -> usize {
        if self.extensions.is_empty() {
            self.layers
        } else {
            self.all_layers
        }
    }

    /// The number of presentation threads beside the primary presentation: the
    /// most that a Compositing Layer Extensions box has (page 224).
    #[must_use]
    pub fn presentation_threads(&self) -> usize {
        let threads = self.extensions.iter().map(|one| one.threads);
        threads.max().unwrap_or(0)
    }

    /// The Codestream Header box in an extension that is of codestream `index`.
    pub(super) fn extended_codestream(&self, index: usize) -> Option<&JpxCodestreamHeader<'a>> {
        // The boxes are in the order of their numbers.
        let after = self
            .extensions
            .partition_point(|one| one.first_codestream <= index);
        let extension = self.extensions.get(after.checked_sub(1)?)?;
        let headers = &extension.codestream_headers;
        let (_, header) = extension.place(index, extension.first_codestream, headers.len())?;
        headers.get(header)
    }

    /// The extension that has layer `index`, its repetition and its header.
    fn extended_layer(
        &self,
        index: usize,
    ) -> Option<(&JpxLayerExtension<'a>, usize, &JpxLayerHeader<'a>)> {
        let after = self
            .extensions
            .partition_point(|one| one.first_layer <= index);
        let extension = self.extensions.get(after.checked_sub(1)?)?;
        let headers = &extension.layer_headers;
        let (repetition, header) = extension.place(index, extension.first_layer, headers.len())?;
        Some((extension, repetition, headers.get(header)?))
    }

    /// The Compositing Layer Header box of layer `index`, wherever it is.
    pub(super) fn own_layer(&self, index: usize) -> Option<&JpxLayerHeader<'a>> {
        self.layer_headers
            .get(index)
            .or_else(|| self.extended_layer(index).map(|(_, _, header)| header))
    }

    /// What the Number List box at `index` of [`Self::metadata`] stands for in
    /// repetition `repetition` of the Compositing Layer Extensions box that it
    /// is in (pages 224 and 225): numbers of what that box repeats follow the
    /// repetition. The box stands for this in a header of that repetition, and
    /// when it is in no header, for this in every repetition.
    ///
    /// Outside those boxes there is one repetition, 0, in which the numbers are
    /// as they are in the file. `None` when there is no such repetition, when
    /// the metadata box is of another kind, and when a number is beyond 32
    /// bits.
    #[must_use]
    pub fn entities(&self, index: usize, repetition: u32) -> Option<Vec<JpxEntity>> {
        let one = self.metadata.get(index)?;
        let JpxMetadata::NumberList(list) = &one.contents else {
            return None;
        };
        let extension = match one.place {
            JpxMetadataPlace::LayerExtension(extension)
            | JpxMetadataPlace::ExtensionCodestreamHeader { extension, .. }
            | JpxMetadataPlace::ExtensionLayerHeader { extension, .. } => {
                Some(self.extensions.get(extension)?)
            }
            _ => None,
        };
        if repetition >= extension.map_or(1, |one| one.repetitions) {
            return None;
        }
        let Some(extension) = extension else {
            return Some(list.clone());
        };
        list.iter()
            .map(|entity| {
                Some(match *entity {
                    JpxEntity::RenderedResult => JpxEntity::RenderedResult,
                    JpxEntity::Codestream(number) => {
                        let number = JpxLayerExtension::mapped(
                            number.into(),
                            self.codestream_headers.len(),
                            extension.first_codestream,
                            extension.codestream_headers.len(),
                            repetition,
                        );
                        JpxEntity::Codestream(number.try_into().ok()?)
                    }
                    JpxEntity::Layer(number) => {
                        let number = JpxLayerExtension::mapped(
                            number.into(),
                            self.layer_headers.len(),
                            extension.first_layer,
                            extension.layer_headers.len(),
                            repetition,
                        );
                        JpxEntity::Layer(number.try_into().ok()?)
                    }
                })
            })
            .collect()
    }
}

/// The codestreams that make layer `layer`, in the order of their channels
/// (M.5.1.1 and M.5.1.2, page 164). None when there is no such layer.
///
/// # Errors
/// [`ContainerError::Unsupported`] for a layer of a Compositing Layer
/// Extensions box whose Codestream Registration box has numbers that the
/// standard gives two meanings, as `docs/jpx.md` explains.
pub fn layer_codestreams(file: &JpxFile<'_>, layer: usize) -> Result<Vec<usize>> {
    if layer >= file.layer_count() {
        return Ok(Vec::new());
    }
    let Some(registration) = file.registration(layer) else {
        return Ok(Vec::from([layer]));
    };
    let numbers = registration.codestreams.iter();
    let numbers = numbers.map(|one| usize::from(one.codestream));
    let Some((extension, repetition, _)) = file
        .extended_layer(layer)
        .filter(|_| layer >= file.layer_headers.len())
    else {
        return Ok(numbers.collect());
    };
    let top = file.codestream_headers.len();
    numbers
        .map(|number| {
            if number >= top && extension.first_codestream != top {
                return Err(ContainerError::Unsupported {
                    offset: None,
                    box_type: Some(LAYER_EXTENSIONS),
                    message: format!(
                        "the creg box of layer {layer} names codestream {number}, which ISO/IEC \
                         15444-2:2021 M.11.21 gives two meanings in a jclx box after another \
                         that has jpch boxes"
                    ),
                }
                .into());
            }
            let count = extension.codestream_headers.len();
            let shift = if number < top { 0 } else { repetition * count };
            Ok(number + shift)
        })
        .collect()
}

/// Read the Compositing Layer Extensions box `item`. What depends on the
/// number of codestreams waits for [`number`].
pub(super) fn extension<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    item: &Item<'a>,
) -> Result<()> {
    let extension = file.extensions.len();
    let children = reader.children(item)?;
    let Some((info, children)) = children
        .split_first()
        .filter(|(info, _)| info.kind() == LAYER_EXTENSIONS_INFO)
    else {
        return Err(item.error("a jclx box does not begin with a jlxi box"));
    };
    let repetitions = info.u32(0)?;
    let (codestreams, layers, threads) = (info.u32(4)?, info.u32(8)?, info.u32(12)?);
    let frames = info.u32(16)?;
    let start = (threads != 0).then(|| info.u32(20)).transpose()?;
    if info.len() != if threads == 0 { 20 } else { 24 } {
        return Err(info.error("the length of a jlxi box does not fit its number of threads"));
    }

    let mut codestream_headers = Vec::new();
    let mut layer_headers = Vec::new();
    let mut groups: Vec<JpxCompositingGroup<'a>> = Vec::new();
    let mut others = false;
    let mut first_metadata = None;
    for child in children {
        if let (LAYER_HEADER | INSTRUCTION_SET, Some(offset)) = (child.kind(), first_metadata) {
            reader.depart(JpxRule::ExtensionMetadataPlace, offset);
        }
        match child.kind() {
            FREE => continue,
            CODESTREAM_HEADER if others => {
                return Err(child.misplaced("after a box of another type in a jclx box"));
            }
            CODESTREAM_HEADER => {
                let header = codestream_headers.len();
                let place = JpxMetadataPlace::ExtensionCodestreamHeader { extension, header };
                codestream_headers.push(codestream_header(reader, file, child, place)?);
                continue;
            }
            LAYER_HEADER => {
                let header = layer_headers.len();
                let place = JpxMetadataPlace::ExtensionLayerHeader { extension, header };
                layer_headers.push(layer_header(reader, file, child, place)?);
                match groups.last_mut() {
                    Some(group) if group.instruction_sets.is_empty() => {
                        group.layer_headers.end = header + 1;
                    }
                    _ => groups.push(JpxCompositingGroup {
                        layer_headers: header..header + 1,
                        instruction_sets: Vec::new(),
                    }),
                }
            }
            INSTRUCTION_SET => {
                let Some(group) = groups.last_mut() else {
                    return Err(child.misplaced("before the jplh boxes of a jclx box"));
                };
                group.instruction_sets.push(instruction_set(child)?);
            }
            _ => {
                first_metadata.get_or_insert(child.record.header_offset);
                reader.resolved(child, |reader, child| {
                    let place = JpxMetadataPlace::LayerExtension(extension);
                    metadata(reader, &mut file.metadata, child, place, None, 0)
                })?;
            }
        }
        others = true;
    }

    let with_instructions = groups
        .iter()
        .filter(|group| !group.instruction_sets.is_empty())
        .count();
    if groups.is_empty() {
        return Err(item.error("a jclx box has no jplh box"));
    }
    for (stated, found) in [
        (codestreams, codestream_headers.len()),
        (layers, layer_headers.len()),
        (threads, with_instructions),
    ] {
        if u64::from(stated) != found as u64 {
            return Err(info.error("a jclx box does not have the boxes that its jlxi box counts"));
        }
    }
    if repetitions == 0 && codestream_headers.is_empty() {
        return Err(
            info.error("a jlxi box leaves its repetitions to jpch boxes that are not there")
        );
    }
    file.extensions.push(JpxLayerExtension {
        repetitions,
        codestream_headers,
        layer_headers,
        groups,
        threads: with_instructions,
        frames: (frames != 0).then_some(frames),
        start,
        first_codestream: 0,
        first_layer: 0,
    });
    Ok(())
}

/// Number the codestreams and layers of the extensions, and find the
/// repetitions that the last one can leave to the codestreams (pages 223 and
/// 224).
pub(super) fn number(file: &mut JpxFile<'_>, items: &[Item<'_>]) -> Result<()> {
    let total = file.codestreams.len();
    let mut codestreams = file.codestream_headers.len();
    let mut layers = file.layer_headers.len();
    let boxes = items.iter().filter(|one| one.kind() == LAYER_EXTENSIONS);
    let mut boxes = boxes.zip(&mut file.extensions).peekable();
    while let Some((item, extension)) = boxes.next() {
        let last = boxes.peek().is_none();
        let unstated =
            extension.repetitions == 0 || extension.threads != 0 && extension.frames.is_none();
        if unstated && !last {
            return Err(item.error(
                "a jclx box that is not the last does not state its repetitions or its frames",
            ));
        }
        let headers = extension.codestream_headers.len();
        if extension.repetitions == 0 {
            let repetitions = total.saturating_sub(codestreams).checked_div(headers);
            extension.repetitions = repetitions
                .and_then(|one| u32::try_from(one).ok())
                .ok_or(ContainerError::SizeOverflow)?;
        }
        extension.first_codestream = codestreams;
        extension.first_layer = layers;
        let after = |first: usize, count: usize| {
            usize::try_from(extension.repetitions)
                .ok()
                .and_then(|repetitions| repetitions.checked_mul(count)?.checked_add(first))
                .ok_or(ContainerError::SizeOverflow)
        };
        codestreams = after(codestreams, headers)?;
        layers = after(layers, extension.layer_headers.len())?;
        if last && codestreams != total {
            return Err(item.error(
                "the file does not have a jpch box for each codestream, with those that jclx \
                 boxes repeat",
            ));
        }
    }
    file.all_layers = layers;
    Ok(())
}

/// The layers of the extensions have codestreams, by the rules of
/// `check_layers` and page 224. `registered` is whether the file has
/// Codestream Registration boxes.
pub(super) fn check_layers(file: &JpxFile<'_>, items: &[Item<'_>], registered: bool) -> Result<()> {
    let top = file.codestream_headers.len();
    let boxes = items.iter().filter(|one| one.kind() == LAYER_EXTENSIONS);
    for (item, extension) in boxes.zip(&file.extensions) {
        if !registered {
            // Layer n is of codestream n.
            let after = extension.repetitions as usize * extension.layer_headers.len();
            if extension.first_layer + after > file.codestreams.len() {
                return Err(
                    item.error("a jclx box makes more layers than codestreams, without creg boxes")
                );
            }
            continue;
        }
        let count = extension.codestream_headers.len();
        for header in &extension.layer_headers {
            let Some(registration) = &header.registration else {
                return Err(item.error("a jplh box has no creg box where another has one"));
            };
            // Beyond the top level, the numbers from Cprev on, by the range
            // that is stated, or from Ctop on, by the mapping.
            let known = |number: usize| {
                number < top
                    || (top..top + count).contains(&number)
                    || (extension.first_codestream..extension.first_codestream + count)
                        .contains(&number)
            };
            let mut numbers = registration.codestreams.iter();
            if !numbers.all(|one| known(one.codestream.into())) {
                return Err(item.error("a creg box names a codestream that is not there"));
            }
        }
    }
    Ok(())
}
