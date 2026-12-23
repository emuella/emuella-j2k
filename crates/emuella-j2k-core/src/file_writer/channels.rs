//! The channels of a written file: palettes, component mapping and channel
//! definitions (ISO/IEC 15444-1:2024 I.5.3.4 to I.5.3.6, PDF pages 174 to 178,
//! and ISO/IEC 15444-15:2019 D.2 and D.6, PDF pages 62 to 64, at the retrieval
//! revisions that the parent module names).

use super::{Channels, FileFormat};
use crate::{J2kError, Result, SampleFormat, container};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

/// The most entries of a palette (`NE`, Table I.12, PDF page 174).
const MAX_ENTRIES: usize = 1024;
/// The most columns of a palette (`NPC`, as above).
const MAX_COLUMNS: usize = 255;
/// The channels that a channel definition's 16-bit index can tell apart
/// (`Cn`, Table I.19, PDF page 178).
const MAX_CHANNELS: usize = 1 << 16;
/// The most channel definitions (`N`, as above).
const MAX_DEFINITIONS: usize = 65_535;

/// Where a channel of a file with a palette comes from (ISO/IEC 15444-1
/// Table I.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileChannelSource {
    /// The samples of this component of the codestream, counted from 0.
    Component(u16),
    /// The entries of a palette column that the samples of a component index.
    Palette {
        /// The component of the codestream, counted from 0.
        component: u16,
        /// The column of the palette, counted from 0.
        column: u8,
    },
}

/// A palette and the channels made with it: the palette and component mapping
/// boxes, of which a file has both or neither (ISO/IEC 15444-1 I.5.3.4 and
/// I.5.3.5).
///
/// ```
/// use emuella_j2k_core::{FileChannelSource, FilePalette, SampleFormat};
///
/// // Two colours, black and orange, for an sRGB file of one component whose
/// // samples are 0 or 1.
/// let columns = [SampleFormat::U8; 3];
/// let values = [0, 0, 0, 255, 160, 0];
/// let mapping = [0, 1, 2].map(|column| FileChannelSource::Palette { component: 0, column });
/// let palette = FilePalette::new(&columns, &values, &mapping);
/// # let _ = palette;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FilePalette<'a> {
    /// The precision and sign of each column: 1 to 255 columns of 1 to 38
    /// bits. Byte order is ignored.
    pub columns: &'a [SampleFormat],
    /// 1 to 1024 entries, each with one value for every column in turn. The
    /// first entry is for the sample 0.
    pub values: &'a [i64],
    /// Where each channel of the file comes from, in the order of channels.
    pub mapping: &'a [FileChannelSource],
}

impl<'a> FilePalette<'a> {
    /// Describe a palette and the channels made with it.
    #[must_use]
    pub const fn new(
        columns: &'a [SampleFormat],
        values: &'a [i64],
        mapping: &'a [FileChannelSource],
    ) -> Self {
        Self {
            columns,
            values,
            mapping,
        }
    }
}

/// What the samples of a channel are (`Typ`, ISO/IEC 15444-1 Table I.16 and
/// ISO/IEC 15444-15 Table D.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileChannelKind {
    /// Samples of the colour that the channel is associated with (0).
    Color,
    /// Opacity, from 0 for transparent to the channel's greatest value for
    /// opaque (1).
    Opacity,
    /// Opacity by which the samples of the associated colours have already
    /// been multiplied (2). The writer multiplies nothing.
    PremultipliedOpacity,
    /// A colour that an application defines, in a JPH file only (3).
    ApplicationDefined,
    /// Samples whose meaning the file does not give (65535).
    Unspecified,
}

/// What a channel is associated with (`Asoc`, ISO/IEC 15444-1 Tables I.17 and
/// I.18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileChannelAssociation {
    /// The whole image (0).
    Image,
    /// One colour of the file's colour space, counted from 1: red is 1 of an
    /// sRGB file, and Cb is 2 of an sYCC one.
    Color(u16),
    /// No colour (65535).
    None,
}

/// A description of one channel, of which a channel may have several.
///
/// Channels are the components of the codestream or, in a file with a
/// [`FilePalette`], those that its mapping lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileChannelDefinition {
    /// The channel, counted from 0.
    pub channel: u16,
    /// What its samples are.
    pub kind: FileChannelKind,
    /// What it is associated with.
    pub association: FileChannelAssociation,
}

impl FileChannelDefinition {
    /// Describe a channel.
    #[must_use]
    pub const fn new(
        channel: u16,
        kind: FileChannelKind,
        association: FileChannelAssociation,
    ) -> Self {
        Self {
            channel,
            kind,
            association,
        }
    }

    /// The channel that holds a colour of the file's colour space, counted
    /// from 1.
    #[must_use]
    pub const fn color(channel: u16, color: u16) -> Self {
        Self::new(
            channel,
            FileChannelKind::Color,
            FileChannelAssociation::Color(color),
        )
    }

    /// The channel that holds the opacity of the whole image.
    #[must_use]
    pub const fn opacity(channel: u16) -> Self {
        Self::new(
            channel,
            FileChannelKind::Opacity,
            FileChannelAssociation::Image,
        )
    }

    /// `Typ` and `Asoc`.
    fn codes(self) -> (u16, u16) {
        let kind = match self.kind {
            FileChannelKind::Color => 0,
            FileChannelKind::Opacity => 1,
            FileChannelKind::PremultipliedOpacity => 2,
            FileChannelKind::ApplicationDefined => 3,
            FileChannelKind::Unspecified => u16::MAX,
        };
        let association = match self.association {
            FileChannelAssociation::Image => 0,
            FileChannelAssociation::Color(color) => color,
            FileChannelAssociation::None => u16::MAX,
        };
        (kind, association)
    }
}

/// A channel as the boxes before the channel definitions make it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Channel {
    /// The component that it comes from.
    component: usize,
    /// Whether it is that component, rather than a palette column that the
    /// component indexes.
    direct: bool,
    /// Whether its own samples are signed.
    signed: bool,
    /// Whether the component's samples are signed.
    signed_component: bool,
}

fn refuse<T>(parameter: &'static str, message: &'static str) -> Result<T> {
    Err(J2kError::InvalidParameter { parameter, message })
}

/// The channels of a file of `components`, or what is wrong with `palette`.
pub(super) fn resolve(
    components: &[container::ComponentSampleFormat],
    palette: Option<&FilePalette<'_>>,
) -> Result<Vec<Channel>> {
    let direct = |component: usize, format: &container::ComponentSampleFormat| Channel {
        component,
        direct: true,
        signed: format.signed,
        signed_component: format.signed,
    };
    let Some(palette) = palette else {
        // I.5.3.5 (PDF page 175): component i is channel i.
        return Ok(components
            .iter()
            .enumerate()
            .map(|(index, format)| direct(index, format))
            .collect());
    };
    check_table(palette)?;
    if !(1..=MAX_CHANNELS).contains(&palette.mapping.len()) {
        return refuse(
            "palette",
            "the mapping of a palette must make 1 to 65536 channels",
        );
    }
    let component = |index: u16| {
        components.get(usize::from(index)).ok_or(J2kError::InvalidParameter {
            parameter: "palette",
            message: "the mapping of a palette names a component that the codestream does not have",
        })
    };
    palette
        .mapping
        .iter()
        .map(|source| match *source {
            FileChannelSource::Component(index) => {
                Ok(direct(usize::from(index), component(index)?))
            }
            FileChannelSource::Palette {
                component: index,
                column,
            } => {
                let signed_component = component(index)?.signed;
                let Some(column) = palette.columns.get(usize::from(column)) else {
                    return refuse(
                        "palette",
                        "the mapping of a palette names a column that it does not have",
                    );
                };
                Ok(Channel {
                    component: usize::from(index),
                    direct: false,
                    signed: column.signed,
                    signed_component,
                })
            }
        })
        .collect()
}

/// Check a palette's columns and values against Tables I.12 and I.13 (PDF
/// pages 174 and 175).
fn check_table(palette: &FilePalette<'_>) -> Result<()> {
    if !(1..=MAX_COLUMNS).contains(&palette.columns.len()) {
        return refuse("palette", "a palette has 1 to 255 columns");
    }
    if palette
        .columns
        .iter()
        .any(|column| !(1..=super::MAX_COMPONENT_BITS).contains(&column.bits_per_sample))
    {
        return refuse("palette", "a palette column has 1 to 38 bits");
    }
    let entries = palette.values.chunks_exact(palette.columns.len());
    if !entries.remainder().is_empty() || !(1..=MAX_ENTRIES).contains(&entries.len()) {
        return refuse(
            "palette",
            "a palette has 1 to 1024 entries, each with one value for every column",
        );
    }
    for entry in entries {
        for (value, column) in entry.iter().zip(palette.columns) {
            let range = if column.signed {
                let half = 1_i64 << (column.bits_per_sample - 1);
                -half..half
            } else {
                0..1_i64 << column.bits_per_sample
            };
            if !range.contains(value) {
                return refuse(
                    "palette",
                    "a palette value does not fit the bits and sign of its column",
                );
            }
        }
    }
    Ok(())
}

/// Check that `definitions`, or with none of them the order of `channels`,
/// give every channel and every colour a meaning that `format` admits.
pub(super) fn check(
    format: FileFormat,
    color: Channels,
    component_transform: bool,
    channels: &[Channel],
    definitions: &[FileChannelDefinition],
) -> Result<()> {
    let colored = if definitions.is_empty() {
        // I.5.3.6 (PDF page 178): channel i is colour i + 1, and all are
        // colours. Where the colour is unspecified, none has a meaning.
        if color.count > channels.len() {
            return refuse(
                "color",
                "the colour has more channels than the codestream or the palette's mapping gives",
            );
        }
        if color.count != 0 && channels.len() > color.count {
            return refuse(
                "channels",
                "channels beyond those of the colour need a channel definition each, as every other channel then does (ISO/IEC 15444-1 I.5.3.6)",
            );
        }
        (0..color.count)
            .map(|index| (index, index + 1))
            .collect::<BTreeSet<_>>()
    } else {
        check_definitions(format, color, channels, definitions)?
    };
    // Table I.10 (PDF page 173) and I.5.3.3 (PDF page 171).
    if colored.iter().any(|&(channel, _)| channels[channel].signed) {
        return refuse(
            "color",
            "the enumerated colour spaces take unsigned channels only, and ICC does not define signed ones (ISO/IEC 15444-1 I.5.3.3)",
        );
    }
    // I.5.3.6 (PDF page 176): red, green and blue, as channels 0, 1 and 2 of
    // the codestream.
    if component_transform {
        if !color.rgb {
            return refuse(
                "color",
                "a codestream with a component transform must hold red, green and blue (ISO/IEC 15444-1 I.5.3.6)",
            );
        }
        if !(0..3).all(|index| colored.contains(&(index, index + 1))) {
            return refuse(
                "channels",
                "a codestream with a component transform must have red, green and blue as channels 0, 1 and 2 (ISO/IEC 15444-1 I.5.3.6)",
            );
        }
        let in_place =
            |(index, channel): (usize, &Channel)| channel.direct && channel.component == index;
        if !channels.iter().take(3).enumerate().all(in_place) {
            return refuse(
                "palette",
                "a codestream with a component transform must have components 0, 1 and 2 as channels 0, 1 and 2, and not through a palette (ISO/IEC 15444-1 I.5.3.6)",
            );
        }
    }
    Ok(())
}

/// Check a list of definitions, and return each channel that is a colour with
/// that colour.
fn check_definitions(
    format: FileFormat,
    color: Channels,
    channels: &[Channel],
    definitions: &[FileChannelDefinition],
) -> Result<BTreeSet<(usize, usize)>> {
    let refuse = |message| refuse("channels", message);
    if definitions.len() > MAX_DEFINITIONS {
        return refuse("a file has at most 65535 channel definitions");
    }
    let mut undescribed = vec![true; channels.len()];
    // The channel of each pair of type and association, and the opacity of
    // each colour with 0 for that of the image.
    let mut pairs = BTreeMap::new();
    let mut opacities = vec![None; color.count + 1];
    let mut colored = BTreeSet::new();
    let mut only_colors = true;
    let mut opacity_count = 0;
    for definition in definitions {
        let index = usize::from(definition.channel);
        let Some(channel) = channels.get(index) else {
            return refuse("a channel definition names a channel that the file does not have");
        };
        undescribed[index] = false;
        let pair = definition.codes();
        // Tables I.17 and I.18 (PDF page 177). What an application's colour
        // is associated with is the application's (ISO/IEC 15444-15 D.6.3).
        if let FileChannelAssociation::Color(associated) = definition.association {
            let known = (1..=color.count).contains(&usize::from(associated));
            if matches!(associated, 0 | u16::MAX)
                || !(known || definition.kind == FileChannelKind::ApplicationDefined)
            {
                return refuse(
                    "a channel definition is associated with a colour that the file's colour does not have: they count from 1",
                );
            }
        }
        match (definition.kind, definition.association) {
            (FileChannelKind::Color, FileChannelAssociation::Color(associated)) => {
                colored.insert((index, usize::from(associated)));
            }
            (FileChannelKind::Color, _) => {
                return refuse("a channel of a colour must be associated with that colour");
            }
            (FileChannelKind::Opacity | FileChannelKind::PremultipliedOpacity, association) => {
                only_colors = false;
                opacity_count += 1;
                // Table I.16 (PDF page 176).
                if channel.signed || channel.signed_component {
                    return refuse("an opacity channel must come from an unsigned component");
                }
                // ISO/IEC 15444-15 D.6.1 (PDF page 63).
                if format == FileFormat::Jph
                    && (opacity_count > 1 || association != FileChannelAssociation::Image)
                {
                    return refuse(
                        "a JPH file has at most one definition of opacity, which must be of the whole image (ISO/IEC 15444-15 D.6.1)",
                    );
                }
                if association != FileChannelAssociation::None {
                    // The image or a colour of it, as checked above.
                    let opacity = &mut opacities[usize::from(pair.1)];
                    let this = (index, definition.kind);
                    if opacity.is_some_and(|other| other != this) {
                        return refuse(TWO_OPACITIES);
                    }
                    *opacity = Some(this);
                }
            }
            (FileChannelKind::ApplicationDefined, _) => {
                only_colors = false;
                if format != FileFormat::Jph {
                    return refuse(
                        "only a JPH file may have a channel of an application-defined colour (ISO/IEC 15444-15 D.6.3)",
                    );
                }
            }
            (FileChannelKind::Unspecified, _) => {}
        }
        // I.5.3.6 (PDF page 177) for JP2, and ISO/IEC 15444-15 D.6.2 (PDF page
        // 63), which lets channels of a JPH file share a pair.
        let shared = format == FileFormat::Jph || pair == (u16::MAX, u16::MAX);
        let same = pairs.entry(pair).or_insert_with(BTreeSet::new);
        if !same.insert(index) {
            return refuse("a channel definition is repeated");
        }
        if same.len() > 1 && !shared {
            return refuse(
                "two channels of a JP2 file may not have the same type and association (ISO/IEC 15444-1 I.5.3.6)",
            );
        }
    }
    // An opacity of the whole image is that of each colour too.
    if let Some(image) = opacities[0]
        && opacities[1..].iter().flatten().any(|other| *other != image)
    {
        return refuse(TWO_OPACITIES);
    }
    if undescribed.contains(&true) {
        return refuse(
            "a file with channel definitions must have one for every channel (ISO/IEC 15444-1 I.5.3.6)",
        );
    }
    if !(1..=color.count).all(|wanted| colored.iter().any(|&(_, found)| found == wanted)) {
        return refuse(
            "a file with channel definitions must have one for every colour (ISO/IEC 15444-1 I.5.3.6)",
        );
    }
    if only_colors
        && channels.len() == color.count
        && colored.iter().all(|&(channel, color)| channel + 1 == color)
    {
        return refuse(
            "a file whose channels are its colours, in their order, may not have channel definitions (ISO/IEC 15444-1 I.5.3.6)",
        );
    }
    Ok(colored)
}

const TWO_OPACITIES: &str = "a colour may have one opacity channel, of one kind, whether of the colour or of the whole image (ISO/IEC 15444-1 I.5.3.6)";

/// Write the palette and component mapping boxes of a palette that
/// [`resolve`] has taken (I.5.3.4 and I.5.3.5, PDF pages 174 and 175).
pub(super) fn write_palette_boxes(
    output: &mut Vec<u8>,
    palette: &FilePalette<'_>,
) -> container::Result<()> {
    let columns = palette.columns;
    let entries = palette.values.len() / columns.len();
    let mut contents = Vec::new();
    // At most MAX_ENTRIES and MAX_COLUMNS.
    contents.extend_from_slice(&(entries as u16).to_be_bytes());
    contents.push(columns.len() as u8);
    for column in columns {
        let format = container::ComponentSampleFormat {
            bits_per_sample: column.bits_per_sample,
            signed: column.signed,
        };
        contents.push(format.to_bpc_byte()?);
    }
    for (value, column) in palette.values.iter().zip(columns.iter().cycle()) {
        // The value in the low bits of whole bytes, below zeros.
        let stored = *value as u64 & ((1 << column.bits_per_sample) - 1);
        let bytes = usize::from(column.bits_per_sample.div_ceil(8));
        contents.extend_from_slice(&stored.to_be_bytes()[8 - bytes..]);
    }
    container::write_box(output, container::boxes::PALETTE, &contents)?;

    contents.clear();
    for source in palette.mapping {
        let (component, kind, column) = match *source {
            FileChannelSource::Component(component) => (component, 0, 0),
            FileChannelSource::Palette { component, column } => (component, 1, column),
        };
        contents.extend_from_slice(&component.to_be_bytes());
        contents.extend_from_slice(&[kind, column]);
    }
    container::write_box(output, container::boxes::COMPONENT_MAPPING, &contents)
}

/// Write the channel definition box of the definitions that [`check`] has
/// taken (I.5.3.6, PDF pages 176 to 178).
pub(super) fn write_definition_box(
    output: &mut Vec<u8>,
    definitions: &[FileChannelDefinition],
) -> container::Result<()> {
    // At most MAX_DEFINITIONS.
    let mut contents = (definitions.len() as u16).to_be_bytes().to_vec();
    for definition in definitions {
        let (kind, association) = definition.codes();
        for field in [definition.channel, kind, association] {
            contents.extend_from_slice(&field.to_be_bytes());
        }
    }
    container::write_box(output, container::boxes::CHANNEL_DEFINITION, &contents)
}
