//! The TIFF references of the JPX files of ISO/IEC 15444-4:2024 Annex H: one
//! uncompressed, chunky RGB image of 8-bit integers or 32-bit floating-point
//! numbers, with at most one more channel, which must be opaque everywhere.

use super::super::{
    MAX_COMPARISON_SAMPLES, TiffEndian, register_tiff_range, tiff_scalar, tiff_u16, tiff_u32,
    tiff_unsigned_values, validate_tiff_inert_bytes, validate_tiff_rational,
};
use super::Samples;
use std::collections::BTreeMap;

const MAX_ENTRIES: usize = 64;

#[derive(Debug, PartialEq)]
pub(super) struct Reference {
    pub(super) width: u32,
    pub(super) height: u32,
    /// Whether a fourth channel, opaque everywhere, was left out.
    pub(super) opaque_channel: bool,
    /// Whether the file has an ICC profile. It is not applied.
    pub(super) icc_profile: bool,
    /// The three colours, as they are stored.
    pub(super) samples: Samples,
}

/// The fields of the one directory, and the byte ranges in use so far.
struct Directory<'a> {
    bytes: &'a [u8],
    endian: TiffEndian,
    entries: BTreeMap<u16, (u16, u32, usize)>,
    ranges: Vec<(usize, usize)>,
}

impl<'a> Directory<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let endian = match bytes.get(..2) {
            Some(b"II") => TiffEndian::Little,
            Some(b"MM") => TiffEndian::Big,
            _ => return Err("TIFF byte-order marker is invalid".to_owned()),
        };
        if tiff_u16(bytes, 2, endian)? != 42 {
            return Err("TIFF classic-file marker is invalid".to_owned());
        }
        let start = tiff_u32(bytes, 4, endian)? as usize;
        let count = usize::from(tiff_u16(bytes, start, endian)?);
        if !(1..=MAX_ENTRIES).contains(&count) {
            return Err("TIFF IFD entry count is outside the worker bound".to_owned());
        }
        let mut ranges = Vec::new();
        register_tiff_range(&mut ranges, 0, 8, bytes.len())?;
        register_tiff_range(&mut ranges, start, 2 + 12 * count + 4, bytes.len())?;
        if tiff_u32(bytes, start + 2 + 12 * count, endian)? != 0 {
            return Err("TIFF contains an unsupported additional IFD".to_owned());
        }
        let mut entries = BTreeMap::new();
        for entry in (0..count).map(|index| start + 2 + 12 * index) {
            let field = (
                tiff_u16(bytes, entry + 2, endian)?,
                tiff_u32(bytes, entry + 4, endian)?,
                entry + 8,
            );
            if entries
                .insert(tiff_u16(bytes, entry, endian)?, field)
                .is_some()
            {
                return Err("TIFF IFD repeats a tag".to_owned());
            }
        }
        Ok(Self {
            bytes,
            endian,
            entries,
            ranges,
        })
    }

    /// The one value of `tag`, when it is there.
    fn scalar(&mut self, tag: u16) -> Result<Option<u32>, String> {
        let Some((kind, count, at)) = self.entries.remove(&tag) else {
            return Ok(None);
        };
        tiff_scalar(self.bytes, self.endian, kind, count, at, &mut self.ranges).map(Some)
    }

    /// Require `tag` to have the value `expected`, or that to be its default.
    fn require(&mut self, tag: u16, expected: u32, optional: bool) -> Result<(), String> {
        match self.scalar(tag)? {
            Some(value) if value == expected => Ok(()),
            None if optional => Ok(()),
            _ => Err(format!("TIFF tag {tag} is not {expected}")),
        }
    }

    /// Every value of `tag`, of which there must be `count`.
    fn values(&mut self, tag: u16, count: usize) -> Result<Vec<u32>, String> {
        let (kind, stated, at) = self
            .entries
            .remove(&tag)
            .ok_or_else(|| format!("TIFF tag {tag} is absent"))?;
        if usize::try_from(stated) != Ok(count) {
            return Err(format!("TIFF tag {tag} does not have {count} values"));
        }
        tiff_unsigned_values(self.bytes, self.endian, kind, stated, at, &mut self.ranges)
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Reference, String> {
    let mut directory = Directory::read(bytes)?;
    let size = |value: Option<u32>| {
        value
            .filter(|value| *value > 0)
            .ok_or("TIFF has no width, height or rows in a strip")
    };
    let width = size(directory.scalar(256)?)?;
    let height = size(directory.scalar(257)?)?;
    let strip_rows = size(directory.scalar(278)?)?;
    let channels = directory.scalar(277)?;
    let channels = channels
        .filter(|channels| (3..=4).contains(channels))
        .ok_or("TIFF does not have three or four channels")? as usize;
    // One image, no compression, RGB, the high bit first, the first row at the
    // top and the first column at the left, and the channels of a point
    // together.
    for (tag, expected, optional) in [
        (254, 0, true),
        (259, 1, false),
        (262, 2, false),
        (266, 1, true),
        (274, 1, true),
        (284, 1, true),
        (317, 1, true),
    ] {
        directory.require(tag, expected, optional)?;
    }
    let depths = directory.values(258, channels)?;
    let formats = if directory.entries.contains_key(&339) {
        directory.values(339, channels)?
    } else {
        vec![1; channels]
    };
    let same = |values: &[u32], one: u32| values.iter().all(|value| *value == one);
    let sample_bytes = if same(&depths, 8) && same(&formats, 1) {
        1
    } else if same(&depths, 32) && same(&formats, 3) {
        4
    } else {
        return Err("TIFF samples are not 8-bit integers or 32-bit numbers".to_owned());
    };
    let opaque_channel = channels == 4;
    if opaque_channel && !(directory.values(338, 1)?[0] <= 2 && sample_bytes == 1) {
        return Err("TIFF has a fourth channel of an unknown kind".to_owned());
    }
    for tag in [282, 283] {
        if let Some((kind, count, at)) = directory.entries.remove(&tag) {
            let ranges = &mut directory.ranges;
            validate_tiff_rational(bytes, directory.endian, kind, count, at, ranges)?;
        }
    }
    if directory.scalar(296)?.is_some_and(|unit| unit > 3) {
        return Err("TIFF resolution unit is unsupported".to_owned());
    }
    let profile = directory.entries.remove(&34675);
    if let Some((kind, count, at)) = profile {
        let ranges = &mut directory.ranges;
        validate_tiff_inert_bytes(bytes, directory.endian, kind, 7, count, at, ranges)?;
    }

    let row = u64::from(width) * (channels * sample_bytes) as u64;
    let samples = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|points| points.checked_mul(channels as u64));
    if samples.is_none_or(|samples| samples > MAX_COMPARISON_SAMPLES) {
        return Err("TIFF sample count exceeds the worker bound".to_owned());
    }
    let strips = height.div_ceil(strip_rows) as usize;
    let offsets = directory.values(273, strips)?;
    let lengths = directory.values(279, strips)?;
    if let Some(tag) = directory.entries.keys().next() {
        return Err(format!("TIFF tag {tag} is unsupported"));
    }
    let mut stored = Vec::with_capacity(strips);
    let mut rows = height;
    for (offset, length) in offsets.into_iter().zip(lengths) {
        let held = rows.min(strip_rows);
        rows -= held;
        if u64::from(length) != row * u64::from(held) {
            return Err("TIFF strip does not have the bytes of its rows".to_owned());
        }
        let (start, length) = (offset as usize, length as usize);
        register_tiff_range(&mut directory.ranges, start, length, bytes.len())?;
        stored.push(&bytes[start..start + length]);
    }

    let channel = |index: usize| {
        stored
            .iter()
            .flat_map(move |strip| strip.chunks_exact(channels * sample_bytes))
            .map(move |point| &point[index * sample_bytes..][..sample_bytes])
    };
    if opaque_channel && channel(3).any(|sample| sample != [255]) {
        return Err("the fourth channel of the TIFF is not opaque everywhere".to_owned());
    }
    let samples = if sample_bytes == 1 {
        let integers = |index| channel(index).map(|sample| i64::from(sample[0])).collect();
        Samples::Integers((0..3).map(integers).collect())
    } else {
        let number = |sample: &[u8]| {
            let value = f64::from(f32::from_bits(tiff_u32(sample, 0, directory.endian)?));
            value
                .is_finite()
                .then_some(value)
                .ok_or_else(|| "a TIFF sample is infinite or not a number".to_owned())
        };
        let numbers = (0..3).map(|index| channel(index).map(number).collect());
        Samples::Numbers(numbers.collect::<Result<_, String>>()?)
    };
    Ok(Reference {
        width,
        height,
        opaque_channel,
        icc_profile: profile.is_some(),
        samples,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A field of the directory: the tag, 3 for SHORT, 4 for LONG, 5 for a
    /// pair of LONG, or 7 for bytes, and the values.
    type Field = (u16, u16, Vec<u32>);

    /// A TIFF with these fields, and one strip for each of `strips`.
    pub(in super::super) fn tiff(big: bool, fields: &[Field], strips: &[Vec<u8>]) -> Vec<u8> {
        let short = |value: u32| {
            let value = value as u16;
            if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let long = |value: u32| {
            if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let mut offsets = Vec::new();
        let mut data = Vec::new();
        for strip in strips {
            offsets.push(8 + data.len() as u32);
            data.extend_from_slice(strip);
        }
        let lengths = strips.iter().map(|strip| strip.len() as u32).collect();
        let mut fields = fields.to_vec();
        for (tag, values) in [(273, offsets), (279, lengths)] {
            if !fields.iter().any(|field| field.0 == tag) {
                fields.push((tag, 4, values));
            }
        }
        fields.sort_by_key(|field| field.0);
        let mut directory = short(fields.len() as u32).to_vec();
        for (tag, kind, values) in fields {
            let count = values.len() as u32 / if kind == 5 { 2 } else { 1 };
            directory.extend([&short(tag.into())[..], &short(kind.into()), &long(count)].concat());
            let mut held: Vec<u8> = match kind {
                3 => values.into_iter().flat_map(short).collect(),
                4 | 5 => values.into_iter().flat_map(long).collect(),
                _ => values.into_iter().map(|value| value as u8).collect(),
            };
            if held.len() > 4 {
                let at = 8 + data.len() as u32;
                data.append(&mut held);
                held = long(at).to_vec();
            }
            held.resize(4, 0);
            directory.extend(held);
        }
        let mark: &[u8] = if big { b"MM" } else { b"II" };
        let start = 8 + data.len() as u32;
        [mark, &short(42), &long(start), &data, &directory, &long(0)].concat()
    }

    /// The fields that every reference has.
    pub(in super::super) fn fields(
        (width, height): (u32, u32),
        rows: u32,
        channels: u32,
        (depth, format): (u32, u32),
    ) -> Vec<Field> {
        let each = |value| vec![value; channels as usize];
        vec![
            (256, 3, vec![width]),
            (257, 4, vec![height]),
            (258, 3, each(depth)),
            (259, 3, vec![1]),
            (262, 3, vec![2]),
            (277, 3, vec![channels]),
            (278, 3, vec![rows]),
            (284, 3, vec![1]),
            (339, 3, each(format)),
        ]
    }

    /// Two points in each of two rows, in two strips, with an opaque channel.
    fn four_channels() -> (Vec<Field>, Vec<Vec<u8>>) {
        let mut fields = fields((2, 2), 1, 4, (8, 1));
        fields.extend([
            (266, 3, vec![1]),
            (274, 3, vec![1]),
            (282, 5, vec![72, 1]),
            (296, 3, vec![2]),
            (338, 3, vec![1]),
            (34675, 7, vec![1, 2, 3, 4, 5]),
        ]);
        let strips = [
            [1, 2, 3, 255, 4, 5, 6, 255],
            [7, 8, 9, 255, 10, 11, 12, 255],
        ];
        (fields, strips.map(Vec::from).to_vec())
    }

    #[test]
    fn reads_integers_in_strips_and_leaves_the_opaque_channel_out() {
        let (fields, strips) = four_channels();
        for big in [false, true] {
            let read = parse(&tiff(big, &fields, &strips)).unwrap();
            let channels = [[1, 4, 7, 10], [2, 5, 8, 11], [3, 6, 9, 12]];
            assert_eq!(
                read,
                Reference {
                    width: 2,
                    height: 2,
                    opaque_channel: true,
                    icc_profile: true,
                    samples: Samples::Integers(channels.map(Vec::from).to_vec()),
                }
            );
        }
        let mut strips = strips;
        strips[1][7] = 254;
        let error = parse(&tiff(true, &fields, &strips)).unwrap_err();
        assert!(error.contains("not opaque"), "{error}");
    }

    #[test]
    fn reads_numbers_as_they_are() {
        let fields = fields((2, 1), 1, 3, (32, 3));
        let values = [0.0, -0.5, 12.25, 1.0, 0.1, 65504.0_f32];
        for big in [false, true] {
            let strip = |values: &[f32]| {
                let bytes = |value: &f32| {
                    if big {
                        value.to_be_bytes()
                    } else {
                        value.to_le_bytes()
                    }
                };
                vec![values.iter().flat_map(bytes).collect::<Vec<_>>()]
            };
            let read = parse(&tiff(big, &fields, &strip(&values))).unwrap();
            assert!(!read.opaque_channel && !read.icc_profile);
            let channels = [[0.0, 1.0], [-0.5, f64::from(0.1_f32)], [12.25, 65504.0]];
            assert_eq!(
                read.samples,
                Samples::Numbers(channels.map(Vec::from).to_vec())
            );
            for broken in [f32::NAN, f32::INFINITY] {
                let mut values = values;
                values[4] = broken;
                let error = parse(&tiff(big, &fields, &strip(&values))).unwrap_err();
                assert!(error.contains("not a number"), "{error}");
            }
        }
    }

    #[test]
    fn refuses_what_it_does_not_read() {
        let (fields, strips) = four_channels();
        let changes: &[(&str, u16, Option<Vec<u32>>)] = &[
            ("no width", 256, Some(vec![0])),
            ("no width", 257, None),
            ("no width", 278, Some(vec![0])),
            ("two values", 256, Some(vec![2, 2])),
            ("a palette", 277, Some(vec![1])),
            ("a palette", 277, Some(vec![5])),
            ("another depth", 258, Some(vec![8, 8, 8, 16])),
            ("too few depths", 258, Some(vec![8, 8, 8])),
            ("signed samples", 339, Some(vec![2; 4])),
            ("compression", 259, Some(vec![5])),
            ("no compression", 259, None),
            ("another colour", 262, Some(vec![6])),
            ("the low bit first", 266, Some(vec![2])),
            ("turned", 274, Some(vec![6])),
            ("planar", 284, Some(vec![2])),
            ("a second kind", 338, Some(vec![3])),
            ("no kind", 338, None),
            ("an unknown unit", 296, Some(vec![4])),
            ("rows without a strip", 278, Some(vec![2])),
            ("a tile", 322, Some(vec![16])),
            ("a strip in the header", 273, Some(vec![0, 16])),
            ("strips that overlap", 273, Some(vec![8, 8])),
            ("a strip beyond the file", 273, Some(vec![8, 1 << 20])),
            ("a strip beyond any file", 273, Some(vec![8, u32::MAX])),
            ("a short strip", 279, Some(vec![8, 7])),
            ("a huge picture", 256, Some(vec![65535])),
        ];
        parse(&tiff(true, &fields, &strips)).unwrap();
        for (what, tag, change) in changes {
            let mut fields = fields.clone();
            fields.retain(|field| field.0 != *tag);
            if let Some(values) = change {
                let long = values.iter().any(|value| *value > 65535);
                fields.push((*tag, if long { 4 } else { 3 }, values.clone()));
            }
            assert!(
                parse(&tiff(true, &fields, &strips)).is_err(),
                "{what}: {tag}"
            );
        }
        let mut twice = fields;
        twice.push((256, 3, vec![2]));
        assert!(parse(&tiff(true, &twice, &strips)).is_err());
    }

    /// Whatever the bytes are, the answer is a picture or an error, and no
    /// more is allocated than the file has samples.
    #[test]
    fn damaged_files_are_errors() {
        let (fields, strips) = four_channels();
        let whole = tiff(false, &fields, &strips);
        for length in 0..whole.len() {
            assert!(parse(&whole[..length]).is_err(), "{length}");
        }
        for at in 0..whole.len() {
            for value in [0, 1, 0x7f, 0x80, 0xff, !whole[at]] {
                let mut changed = whole.clone();
                changed[at] = value;
                if let Ok(read) = parse(&changed) {
                    let Samples::Integers(channels) = read.samples else {
                        panic!("8-bit samples became numbers");
                    };
                    let points = (read.width * read.height) as usize;
                    assert!(channels.iter().all(|channel| channel.len() == points));
                }
            }
        }
        let mut second = whole;
        let end = second.len() - 4;
        second[end] = 8;
        assert!(parse(&second).unwrap_err().contains("additional IFD"));
    }
}
