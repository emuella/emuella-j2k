//! The channels of a compositing layer: where each comes from, which colour or
//! opacity it carries, and what number each of its samples stands for.

use super::{Member, disagreement, invalid};
use crate::general_presentation::{channel_format, unsupported_presentation};
use crate::*;
use alloc::collections::BTreeMap;
use alloc::format;

/// Bits that stand for a number that is not an integer.
const FRACTIONAL_PRECISION: u8 = 16;
/// An association with no colour (M.11.7.5, page 202).
const NO_COLOUR: u16 = 0xffff;

/// A channel of the layer.
pub(super) struct Channel<'a> {
    pub(super) member: &'a Member,
    pub(super) component: u16,
    /// The palette column that the component selects from.
    pub(super) column: Option<u8>,
    /// Of the component, or of the palette column.
    pub(super) format: JpxSampleFormat,
}

/// Every channel, by number: those of the first codestream, and then those of
/// the next (M.5.1.2, page 164). In each, the order is that of the Component
/// Mapping box, or of the components.
pub(super) fn layer_channels<'a>(
    file: &JpxFile<'_>,
    members: &'a [Member],
) -> Result<Vec<Channel<'a>>> {
    let mut channels = Vec::new();
    for member in members {
        let number = member.codestream;
        let header = file.image_header(number).ok_or_else(disagreement)?;
        let missing = || {
            invalid(format!(
                "a channel of codestream {number} is made from a component or a palette column \
                 that the file does not have"
            ))
        };
        let mapping = file.component_mapping(number);
        let count = mapping.map_or(usize::from(header.components), <[_]>::len);
        // Boxes give the number of a channel in 16 bits.
        if channels.len() + count > usize::from(u16::MAX) + 1 {
            return Err(invalid("a layer has more channels than boxes can number"));
        }
        for index in 0..count {
            let source = match mapping {
                Some(mapping) => mapping[index],
                None => JpxChannelSource::Component(index as u16),
            };
            let (component, column) = match source {
                JpxChannelSource::Component(component) => (component, None),
                JpxChannelSource::Palette { component, column } => (component, Some(column)),
                _ => return Err(missing()),
            };
            let direct = file.component_format(number, component);
            let format = match column {
                None => direct,
                Some(column) => file
                    .palette(number)
                    .and_then(|palette| palette.columns.get(usize::from(column)).copied())
                    .filter(|_| direct.is_some()),
            };
            channels.push(Channel {
                member,
                component,
                column,
                format: format.ok_or_else(missing)?,
            });
        }
    }
    Ok(channels)
}

/// The values of column `column` of `palette` (Part 1, I.5.3.4): each in the low
/// bits of whole big-endian bytes, row by row.
pub(super) fn table(palette: Option<&JpxPalette<'_>>, column: u8) -> Result<Vec<i64>> {
    let missing = || invalid("a palette has fewer values than its entries and columns need");
    let palette = palette.ok_or_else(missing)?;
    let column = usize::from(column);
    let width = |format: &JpxSampleFormat| usize::from(format.bits_per_sample.div_ceil(8));
    let format = palette.columns.get(column).ok_or_else(missing)?;
    let row = palette.columns.iter().map(width).sum::<usize>();
    let start = palette.columns[..column].iter().map(width).sum::<usize>();
    (0..usize::from(palette.entries))
        .map(|entry| {
            let at = entry * row + start;
            let bytes = palette
                .values
                .get(at..at + width(format))
                .ok_or_else(missing)?;
            Ok(stored_value(bytes, *format))
        })
        .collect()
}

/// The number in the low bits of big-endian `bytes`, of which there are no more
/// than eight.
fn stored_value(bytes: &[u8], format: JpxSampleFormat) -> i64 {
    let bits = u32::from(format.bits_per_sample).clamp(1, 63);
    let raw = bytes
        .iter()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    let raw = raw & ((1 << bits) - 1);
    if format.signed && raw >> (bits - 1) == 1 {
        raw as i64 - (1 << bits)
    } else {
        raw as i64
    }
}

/// The channels whose samples the image needs, in the order of their first use.
#[derive(Clone, Default)]
pub(super) struct Used(Vec<usize>);

impl Used {
    fn slot(&mut self, channel: usize) -> usize {
        self.0
            .iter()
            .position(|used| *used == channel)
            .unwrap_or_else(|| {
                self.0.push(channel);
                self.0.len() - 1
            })
    }

    pub(super) fn channels(&self) -> &[usize] {
        &self.0
    }
}

/// What a channel's samples stand for (M.11.7.8, pages 206 and 207).
#[derive(Clone)]
pub(super) struct Number {
    /// The channel, by its place in [`Used`].
    pub(super) slot: usize,
    format: JpxSampleFormat,
    kind: Kind,
    /// The nominal maximum (Table M.24bis, page 195). A mantissa and its
    /// exponent make a floating-point number.
    pub(super) maximum: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Integer,
    /// With the place of the exponent's channel.
    Mantissa(usize),
    Fixed {
        fraction_bits: u16,
    },
    Floating {
        mantissa_bits: u32,
    },
}

impl Number {
    fn new(slot: usize, format: JpxSampleFormat, kind: Kind) -> Result<Self> {
        let maximum = if kind == Kind::Integer {
            let bits = format.bits_per_sample - u8::from(format.signed);
            if bits == 0 {
                return Err(unsupported(
                    UnsupportedFeature::ColorModel,
                    "signed samples of one bit have no nominal maximum to be a colour by",
                ));
            }
            restricted_icc::maximum(bits)
        } else {
            1.0
        };
        Ok(Self {
            slot,
            format,
            kind,
            maximum,
        })
    }

    pub(super) fn signed(&self) -> bool {
        self.format.signed
    }

    pub(super) fn is_integer(&self) -> bool {
        self.kind == Kind::Integer
    }

    /// Whether the samples can be those of an image as they are.
    pub(super) fn is_exact(&self) -> bool {
        self.is_integer() && !self.signed()
    }

    /// The format of samples that are given as they are.
    pub(super) fn exact(&self) -> Result<SampleFormat> {
        channel_format(self.format.bits_per_sample, false)
    }

    /// The precision that an image needs for these numbers.
    pub(super) fn precision(&self) -> u8 {
        if self.is_integer() {
            self.format.bits_per_sample
        } else {
            FRACTIONAL_PRECISION
        }
    }

    /// The bits of a sample.
    pub(super) fn bits(&self) -> u8 {
        self.format.bits_per_sample
    }

    /// The number at `at` in `rows`. One that is not an integer is clipped to
    /// its nominal range, 0 to 1, or -1 to 1 for a signed channel (Table
    /// M.24bis, note 1).
    pub(super) fn value(&self, rows: &[Vec<i64>], at: usize) -> Result<f64> {
        let raw = rows[self.slot][at];
        let value = match self.kind {
            Kind::Integer => return Ok(raw as f64),
            Kind::Mantissa(_) if raw == 0 => 0.0,
            Kind::Mantissa(exponent) => {
                raw as f64 * power_of_two(rows[exponent][at].saturating_sub(136))
            }
            Kind::Fixed { fraction_bits } => raw as f64 * power_of_two(-i64::from(fraction_bits)),
            Kind::Floating { mantissa_bits } => {
                floating_point(raw, self.format.bits_per_sample, mantissa_bits)
            }
        };
        if value.is_nan() {
            return Err(unsupported(
                UnsupportedFeature::ColorModel,
                "a sample of the layer is not a number, so it has no colour",
            ));
        }
        Ok(value.clamp(if self.signed() { -1.0 } else { 0.0 }, 1.0))
    }
}

/// The number that the low `bits` bits of `raw` encode as in IEEE 60559: a sign,
/// an exponent, and a mantissa of `mantissa_bits` bits (page 207).
pub(super) fn floating_point(raw: i64, bits: u8, mantissa_bits: u32) -> f64 {
    let exponent_bits = u32::from(bits) - 1 - mantissa_bits;
    let field = |low: u32, count: u32| (raw as u64 >> low) & ((1 << count) - 1);
    let mantissa = field(0, mantissa_bits) as f64 * power_of_two(-i64::from(mantissa_bits));
    let exponent = field(mantissa_bits, exponent_bits) as i64;
    let bias = (1_i64 << (exponent_bits - 1)) - 1;
    let magnitude = if exponent == 0 {
        mantissa * power_of_two(1 - bias)
    } else if exponent < (1 << exponent_bits) - 1 {
        (1.0 + mantissa) * power_of_two(exponent - bias)
    } else if mantissa == 0.0 {
        f64::INFINITY
    } else {
        f64::NAN
    };
    if field(u32::from(bits) - 1, 1) == 1 {
        -magnitude
    } else {
        magnitude
    }
}

/// Two to the power of `exponent`: 0 and infinity beyond what `f64` holds.
pub(super) fn power_of_two(exponent: i64) -> f64 {
    match exponent {
        1024.. => f64::INFINITY,
        -1022..=1023 => f64::from_bits(((exponent + 1023) as u64) << 52),
        -1074..=-1023 => f64::from_bits(1 << (exponent + 1074)),
        _ => 0.0,
    }
}

/// What the layer's channels are for.
#[derive(Clone)]
pub(super) struct Meaning {
    /// The channel of each colour, in order.
    pub(super) colours: Vec<Number>,
    pub(super) opacity: Option<Opacity>,
}

#[derive(Clone)]
pub(super) enum Opacity {
    Channel {
        number: Number,
        premultiplied: bool,
    },
    /// A chroma key: the value of each channel, by its place in [`Used`].
    Key(Vec<(usize, i64)>),
}

/// A channel description, or the one that applies without a Channel Definition
/// box.
#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub(super) channel: usize,
    pub(super) kind: u16,
    pub(super) association: u16,
}

impl Entry {
    /// Whether the channel is of a colour, or of all of them.
    pub(super) fn is_colour(&self) -> bool {
        self.kind == 0 && self.association != NO_COLOUR
    }
}

/// What `layer` says of `channels`, each of which it has.
pub(super) fn entries(
    file: &JpxFile<'_>,
    layer: usize,
    channels: &[Channel<'_>],
) -> Result<Vec<Entry>> {
    // Without definitions channel `i` is colour `i + 1`.
    let ordered = |count: usize| {
        (0..count)
            .map(|channel| Entry {
                channel,
                kind: 0,
                association: u16::try_from(channel + 1).unwrap_or(NO_COLOUR),
            })
            .collect::<Vec<_>>()
    };
    let opacity = file.opacity(layer);
    let entries: Vec<_> = match opacity {
        Some(JpxOpacity::LastChannel | JpxOpacity::PremultipliedLastChannel) => {
            let last = channels.len().saturating_sub(1);
            let mut entries = ordered(last);
            entries.push(Entry {
                channel: last,
                kind: if opacity == Some(&JpxOpacity::LastChannel) {
                    1
                } else {
                    2
                },
                association: 0,
            });
            entries
        }
        Some(_) => ordered(channels.len()),
        None => match file.channel_definitions(layer) {
            Some(definitions) => definitions
                .iter()
                .map(|one| Entry {
                    channel: usize::from(one.channel),
                    kind: one.kind,
                    association: one.association,
                })
                .collect(),
            None => ordered(channels.len()),
        },
    };
    if entries.iter().any(|entry| entry.channel >= channels.len()) {
        return Err(invalid(
            "a channel definition is of a channel that the layer does not have",
        ));
    }
    Ok(entries)
}

/// What each colour specification of a layer makes of its channels. That
/// depends on the number of its colours alone, and a layer can have many
/// specifications and many channels, so it is worked out once for each number.
pub(super) struct Meanings<'a> {
    file: &'a JpxFile<'a>,
    layer: usize,
    channels: &'a [Channel<'a>],
    /// What the file says of the channels, whatever the colours are.
    stated: Option<Result<(Vec<Entry>, Numbers<'a>)>>,
    /// By number of colours.
    known: BTreeMap<usize, Result<(Used, Meaning)>>,
}

impl<'a> Meanings<'a> {
    /// Those of `layer`, which has `channels`.
    pub(super) fn new(file: &'a JpxFile<'a>, layer: usize, channels: &'a [Channel<'a>]) -> Self {
        Self {
            file,
            layer,
            channels,
            stated: None,
            known: BTreeMap::new(),
        }
    }

    /// Which channels carry `colours` colours and the opacity of the layer.
    pub(super) fn of(&mut self, colours: usize) -> Result<(Used, Meaning)> {
        let Self {
            file,
            layer,
            channels,
            stated,
            known,
        } = self;
        let work = || {
            let (entries, numbers) = stated
                .get_or_insert_with(|| {
                    let entries = entries(file, *layer, channels)?;
                    let numbers = Numbers::new(file.pixel_formats(*layer), channels, &entries)?;
                    Ok((entries, numbers))
                })
                .as_ref()
                .map_err(Clone::clone)?;
            let mut used = Used::default();
            let opacity = file.opacity(*layer);
            let meaning = meaning(opacity, channels, entries, numbers, colours, &mut used)?;
            Ok((used, meaning))
        };
        known.entry(colours).or_insert_with(work).clone()
    }
}

/// Which of `channels` carry the `colours` colours and the opacity of a layer
/// that has `opacity`.
fn meaning(
    opacity: Option<&JpxOpacity<'_>>,
    channels: &[Channel<'_>],
    entries: &[Entry],
    numbers: &Numbers<'_>,
    colours: usize,
    used: &mut Used,
) -> Result<Meaning> {
    let roles = Roles::new(entries, numbers, colours)?;
    let colours = roles
        .colours
        .iter()
        .map(|entry| numbers.number(entry, used))
        .collect::<Result<Vec<_>>>()?;
    let opacity = match (roles.opacity, opacity) {
        (
            _,
            Some(JpxOpacity::ChromaKey {
                channels: n,
                values,
            }),
        ) => Some(Opacity::Key(chroma_key(channels, *n, values, used)?)),
        (Some(entry), _) => {
            let number = numbers.number(&entry, used)?;
            if number.is_integer() && number.signed() {
                return Err(invalid("an opacity channel has signed samples"));
            }
            Some(Opacity::Channel {
                number,
                premultiplied: entry.kind == 2,
            })
        }
        (None, _) => None,
    };
    Ok(Meaning { colours, opacity })
}

/// The channel of each colour, and the opacity that all of them share.
struct Roles {
    colours: Vec<Entry>,
    opacity: Option<Entry>,
}

impl Roles {
    fn new(entries: &[Entry], numbers: &Numbers<'_>, count: usize) -> Result<Self> {
        let mut colours = alloc::vec![None::<Entry>; count];
        let mut whole = None::<Entry>;
        let mut own = alloc::vec![None::<Entry>; count];
        for entry in entries {
            // The kind of an exponent's channel is ignored (page 207), and one of
            // no stated kind is not of the image.
            if numbers.is_exponent(entry.channel) || entry.kind > 2 {
                continue;
            }
            let place = match entry.association {
                0 if entry.kind == 0 => {
                    return Err(unsupported_presentation(
                        "a channel that is a colour of the whole image has no rendered meaning",
                    ));
                }
                0 => &mut whole,
                NO_COLOUR => {
                    return Err(unsupported_presentation(
                        "a colour or opacity channel that is associated with no colour has no \
                         rendered meaning",
                    ));
                }
                colour if usize::from(colour) > count => {
                    return Err(unsupported(
                        UnsupportedFeature::ColorModel,
                        "a channel is of a colour that the layer's colourspace does not have",
                    ));
                }
                colour if entry.kind == 0 => &mut colours[usize::from(colour) - 1],
                colour => &mut own[usize::from(colour) - 1],
            };
            if place.is_some_and(|other| (other.channel, other.kind) != (entry.channel, entry.kind))
            {
                return Err(unsupported_presentation(
                    "several channels of one colour, or of its opacity, are not combined",
                ));
            }
            *place = Some(*entry);
        }
        let colours = colours
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid("the layer has no channel for a colour of its colourspace"))?;
        let same = |one: &Option<Entry>, other: &Option<Entry>| {
            let key = |entry: &Option<Entry>| entry.map(|entry| (entry.channel, entry.kind));
            key(one) == key(other)
        };
        let opacity = if own.iter().all(Option::is_none) {
            whole
        } else if own.iter().any(|one| !same(one, &own[0]))
            || whole.is_some() && !same(&whole, &own[0])
        {
            return Err(unsupported_presentation(
                "colour-specific opacity that differs between colours is not implemented",
            ));
        } else {
            own[0]
        };
        Ok(Self { colours, opacity })
    }
}

/// How the samples of each channel are numbers.
pub(super) struct Numbers<'a> {
    channels: &'a [Channel<'a>],
    /// By channel, when the layer has a Pixel Format box.
    formats: Option<Vec<Option<JpxChannelFormat>>>,
    exponents: Exponents,
}

/// The channels of exponents.
#[derive(Default)]
struct Exponents {
    all: Option<Exponent>,
    by_association: BTreeMap<u16, Exponent>,
}

/// What there is of the channels of exponents in one place.
#[derive(Clone, Copy, PartialEq)]
enum Exponent {
    One(usize),
    Several,
}

impl Exponent {
    /// `this` with `other` beside it.
    fn with(this: Option<Self>, other: Option<Self>) -> Option<Self> {
        match (this, other) {
            (Some(this), Some(other)) if this != other => Some(Self::Several),
            _ => this.or(other),
        }
    }
}

impl<'a> Numbers<'a> {
    pub(super) fn new(
        stated: Option<&[JpxPixelFormat]>,
        channels: &'a [Channel<'a>],
        entries: &[Entry],
    ) -> Result<Self> {
        let formats = stated
            .map(|stated| {
                let mut formats = alloc::vec![None; channels.len()];
                for one in stated {
                    let place = formats.get_mut(usize::from(one.channel)).ok_or_else(|| {
                        invalid("a pixel format is of a channel that the layer does not have")
                    })?;
                    if place.replace(one.format).is_some() {
                        return Err(invalid("a channel has more than one pixel format"));
                    }
                }
                Ok(formats)
            })
            .transpose()?;
        let mut numbers = Self {
            channels,
            formats,
            exponents: Exponents::default(),
        };
        for entry in entries {
            if entry.association == NO_COLOUR || !numbers.is_exponent(entry.channel) {
                continue;
            }
            let one = Some(Exponent::One(entry.channel));
            let Exponents {
                all,
                by_association,
            } = &mut numbers.exponents;
            *all = Exponent::with(*all, one);
            let own = by_association.get(&entry.association).copied();
            if let Some(own) = Exponent::with(own, one) {
                by_association.insert(entry.association, own);
            }
        }
        Ok(numbers)
    }

    /// Check that the samples of each channel can be numbers in its format, and
    /// that each channel of mantissas has one of exponents (M.11.7.8, page 207).
    /// `entries` are those that the numbers are made with.
    pub(super) fn check(&self, entries: &[Entry]) -> Result<()> {
        let mut associations = alloc::vec![Vec::new(); self.channels.len()];
        for entry in entries {
            associations[entry.channel].push(entry.association);
        }
        for (channel, stated) in self.formats.iter().flatten().enumerate() {
            let Some(stated) = *stated else { continue };
            fits(stated, self.channels[channel].format)?;
            if stated != JpxChannelFormat::Mantissa {
                continue;
            }
            let own = &mut associations[channel];
            if own.is_empty() {
                own.push(NO_COLOUR);
            }
            for &association in own.iter() {
                match self.exponent(association) {
                    Ok(_) | Err(J2kError::Unsupported { .. }) => {}
                    Err(other) => return Err(other),
                }
            }
        }
        Ok(())
    }

    /// Whether the samples of `channel` are the integers that they are coded as.
    pub(super) fn is_integer(&self, channel: usize) -> bool {
        self.formats
            .as_ref()
            .is_none_or(|formats| formats[channel] == Some(JpxChannelFormat::Integer))
    }

    fn is_exponent(&self, channel: usize) -> bool {
        self.formats
            .as_ref()
            .is_some_and(|formats| formats[channel] == Some(JpxChannelFormat::Exponent))
    }

    fn number(&self, entry: &Entry, used: &mut Used) -> Result<Number> {
        let format = self.channels[entry.channel].format;
        let stated = match &self.formats {
            None => JpxChannelFormat::Integer,
            Some(formats) => formats[entry.channel].ok_or_else(|| {
                invalid("the Pixel Format box has no entry for a channel that the layer uses")
            })?,
        };
        fits(stated, format)?;
        let slot = used.slot(entry.channel);
        let kind = match stated {
            JpxChannelFormat::Integer => Kind::Integer,
            JpxChannelFormat::Mantissa => {
                Kind::Mantissa(used.slot(self.exponent(entry.association)?))
            }
            JpxChannelFormat::FixedPoint { fraction_bits } => Kind::Fixed { fraction_bits },
            JpxChannelFormat::FloatingPoint { mantissa_bits } => Kind::Floating {
                mantissa_bits: mantissa_bits.into(),
            },
            _ => {
                return Err(unsupported_presentation(
                    "a pixel format that is not known has no rendered meaning",
                ));
            }
        };
        Number::new(slot, format, kind)
    }

    /// The channel of the exponent for a mantissa that is associated with
    /// `association`: one of the same colour or of the whole image, and any for
    /// a mantissa of the whole image (page 207, note 2).
    fn exponent(&self, association: u16) -> Result<usize> {
        let of = |association| self.exponents.by_association.get(association).copied();
        let found = if association == 0 {
            self.exponents.all
        } else {
            Exponent::with(of(&association), of(&0))
        };
        match found {
            Some(Exponent::One(channel)) => Ok(channel),
            Some(Exponent::Several) => Err(unsupported_presentation(
                "a channel of mantissas with several channels of exponents has no one meaning",
            )),
            None => Err(invalid(
                "a channel of mantissas has no channel of exponents",
            )),
        }
    }
}

/// Check that samples of `format` have the fraction or the mantissa that
/// `stated` gives them (Table M.35bis, page 207).
fn fits(stated: JpxChannelFormat, format: JpxSampleFormat) -> Result<()> {
    let bits = u32::from(format.bits_per_sample);
    let least = match stated {
        JpxChannelFormat::FixedPoint { fraction_bits } => u32::from(fraction_bits),
        // A sign and one bit of exponent at least.
        JpxChannelFormat::FloatingPoint { mantissa_bits } => u32::from(mantissa_bits) + 2,
        _ => 0,
    };
    if bits < least {
        return Err(invalid(
            "a pixel format needs more bits than the samples of its channel have",
        ));
    }
    Ok(())
}

/// The values of [`key_values`], by the places of the channels in `used`.
fn chroma_key(
    channels: &[Channel<'_>],
    count: u8,
    values: &[u8],
    used: &mut Used,
) -> Result<Vec<(usize, i64)>> {
    let values = key_values(channels, count, values)?;
    let places = (0..channels.len()).map(|channel| used.slot(channel));
    Ok(places.zip(values).collect())
}

/// The value of each channel in the colour that is transparent (M.11.7.6, page
/// 204), which is compared with the samples before they stand for numbers.
pub(super) fn key_values(channels: &[Channel<'_>], count: u8, values: &[u8]) -> Result<Vec<i64>> {
    if usize::from(count) != channels.len() {
        return Err(invalid(
            "a chroma key does not have one value for each channel of the layer",
        ));
    }
    let mut key = Vec::new();
    let mut rest = values;
    for channel in channels {
        let bytes = usize::from(channel.format.bits_per_sample.div_ceil(8));
        let (value, after) = rest
            .split_at_checked(bytes)
            .ok_or_else(|| invalid("a chroma key has fewer bytes than its channels need"))?;
        rest = after;
        let number = stored_value(value, channel.format);
        // The bits above the value repeat its sign.
        if number.to_be_bytes()[8 - bytes..] != *value {
            return Err(invalid(
                "a chroma key has a value that its channel's precision does not hold",
            ));
        }
        key.push(number);
    }
    if !rest.is_empty() {
        return Err(invalid(
            "a chroma key has more bytes than its channels need",
        ));
    }
    Ok(key)
}
