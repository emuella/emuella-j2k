//! Finding samples through the sample tables, which stay in the file as it
//! stores them.

use super::{
    Boxes, FieldCoding, Fields, VideoDescription, at, children, full_box, refused, refused_type,
    required,
};
use crate::{BoxRecord, FourCc, Result, boxes, invalid};
use alloc::format;

const DECODING_TIMES: FourCc = FourCc::new(*b"stts");
const COMPOSITION_OFFSETS: FourCc = FourCc::new(*b"ctts");
const SIZES: FourCc = FourCc::new(*b"stsz");
const COMPACT_SIZES: FourCc = FourCc::new(*b"stz2");
const SAMPLES_TO_CHUNKS: FourCc = FourCc::new(*b"stsc");
const CHUNK_OFFSETS: FourCc = FourCc::new(*b"stco");
const LARGE_CHUNK_OFFSETS: FourCc = FourCc::new(*b"co64");

/// One sample of a track: a frame, or audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sample<'a> {
    /// Place in the track, counted from zero in decoding order.
    pub index: u32,
    /// Place in the file of the first byte.
    pub offset: u64,
    /// The bytes, borrowed from the file.
    pub data: &'a [u8],
    /// Which of the track's descriptions applies, counted from zero.
    pub description: usize,
    /// When to decode the sample, in units of the media's timescale from the
    /// start of the media.
    pub decode_time: u64,
    /// The time from decoding this sample to decoding the next, in the same
    /// units. Zero is possible for the last one alone.
    pub duration: u32,
    /// When to show the sample, on the same clock as `decode_time`, before any
    /// edit list applies. The two differ only in a file that says so.
    pub composition_time: u64,
}

/// One frame of a Motion JPEG 2000 track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Frame<'a> {
    /// The sample that holds the frame.
    pub sample: Sample<'a>,
    /// The codestream of the whole frame, or of the field stored first.
    pub first: Codestream<'a>,
    /// The codestream of the field stored second, where the frame has two.
    pub second: Option<Codestream<'a>>,
}

/// A codestream in one or two pieces, borrowed from the file.
///
/// The codestream is `prefix` and then `body` (Part 3, 6.1.1, page 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Codestream<'a> {
    /// What the sample entry holds for every codestream. Most often empty.
    pub prefix: &'a [u8],
    /// What the sample holds.
    pub body: &'a [u8],
}

/// The sample tables of one track, checked against each other.
#[derive(Debug, Clone, Copy)]
pub(super) struct SampleTables<'a> {
    input: &'a [u8],
    count: u32,
    duration: u64,
    sizes: Sizes<'a>,
    /// Counts of samples, each with their duration.
    durations: &'a [[u8; 8]],
    /// Counts of samples, each with their composition offset.
    composition_offsets: Option<&'a [[u8; 8]]>,
    runs: &'a [[u8; 12]],
    chunks: ChunkOffsets<'a>,
}

#[derive(Debug, Clone, Copy)]
enum Sizes<'a> {
    /// Every sample has this size.
    Constant(u32),
    Bits4(&'a [u8]),
    Bits8(&'a [u8]),
    Bits16(&'a [[u8; 2]]),
    Bits32(&'a [[u8; 4]]),
}

impl Sizes<'_> {
    fn get(self, index: u32) -> Option<u32> {
        let index = usize::try_from(index).ok()?;
        match self {
            Self::Constant(size) => Some(size),
            Self::Bits4(sizes) => sizes.get(index / 2).map(|pair| {
                u32::from(if index.is_multiple_of(2) {
                    pair >> 4
                } else {
                    pair & 0xf
                })
            }),
            Self::Bits8(sizes) => sizes.get(index).copied().map(u32::from),
            Self::Bits16(sizes) => sizes
                .get(index)
                .map(|size| u16::from_be_bytes(*size).into()),
            Self::Bits32(sizes) => sizes.get(index).map(|size| u32::from_be_bytes(*size)),
        }
    }

    /// The bytes in `count` samples from `first`, all of which exist. A sum
    /// of fewer than 2^32 numbers below 2^32 does not overflow.
    fn sum(self, first: u32, count: u32) -> u64 {
        match self {
            Self::Constant(size) => u64::from(size) * u64::from(count),
            _ => (first..first + count)
                .filter_map(|index| self.get(index))
                .map(u64::from)
                .sum(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ChunkOffsets<'a> {
    Bits32(&'a [[u8; 4]]),
    Bits64(&'a [[u8; 8]]),
}

impl ChunkOffsets<'_> {
    fn get(self, chunk: u32) -> Option<u64> {
        let chunk = usize::try_from(chunk).ok()?;
        match self {
            Self::Bits32(offsets) => offsets
                .get(chunk)
                .map(|offset| u32::from_be_bytes(*offset).into()),
            Self::Bits64(offsets) => offsets.get(chunk).map(|offset| u64::from_be_bytes(*offset)),
        }
    }
}

/// Chunks that follow each other and are alike.
#[derive(Debug, Clone, Copy)]
struct Run {
    /// The first of the chunks, counted from one as in the file.
    first_chunk: u32,
    samples_per_chunk: u32,
    /// Counted from one as in the file.
    description: u32,
}

impl Run {
    fn new(entry: &[u8; 12]) -> Self {
        let [a, b, c, d, e, f, g, h, i, j, k, l] = *entry;
        Self {
            first_chunk: u32::from_be_bytes([a, b, c, d]),
            samples_per_chunk: u32::from_be_bytes([e, f, g, h]),
            description: u32::from_be_bytes([i, j, k, l]),
        }
    }
}

/// The two numbers of a run-length entry.
fn pair(entry: &[u8; 8]) -> (u32, u32) {
    let [a, b, c, d, e, f, g, h] = *entry;
    (
        u32::from_be_bytes([a, b, c, d]),
        u32::from_be_bytes([e, f, g, h]),
    )
}

impl<'a> SampleTables<'a> {
    /// Reads and checks the tables of a track with `descriptions` sample
    /// entries (Part 12, 8.6.1 and 8.7, pages 57 to 73).
    ///
    /// The work is linear in the lengths of the tables, so a count that no
    /// table backs costs nothing.
    pub(super) fn read(input: &'a [u8], table: &BoxRecord, descriptions: usize) -> Result<Self> {
        let [times, offsets, sizes, compact, runs, chunks, large] = children(
            input,
            table,
            [
                DECODING_TIMES,
                COMPOSITION_OFFSETS,
                SIZES,
                COMPACT_SIZES,
                SAMPLES_TO_CHUNKS,
                CHUNK_OFFSETS,
                LARGE_CHUNK_OFFSETS,
            ],
        )?;
        let (count, sizes) = match (sizes, compact) {
            (Some(sizes), None) => read_sizes(input, &sizes)?,
            (None, Some(compact)) => read_compact_sizes(input, &compact)?,
            _ => return Err(at(table, "one box of sample sizes is required")),
        };
        let (durations, duration) =
            read_durations(input, &required(times, table, DECODING_TIMES)?, count)?;
        let composition_offsets = offsets
            .map(|offsets| read_composition_offsets(input, &offsets, count))
            .transpose()?;

        let runs_record = required(runs, table, SAMPLES_TO_CHUNKS)?;
        let (_, _, mut fields) = full_box(input, &runs_record, 0)?;
        let run_count = fields.u32()?;
        let runs = fields.table(run_count)?;
        let (chunks_record, chunk_count, chunks) = match (chunks, large) {
            (Some(record), None) => {
                let (count, table) = counted(input, &record)?;
                (record, count, ChunkOffsets::Bits32(table))
            }
            (None, Some(record)) => {
                let (count, table) = counted(input, &record)?;
                (record, count, ChunkOffsets::Bits64(table))
            }
            _ => return Err(at(table, "one box of chunk offsets is required")),
        };
        let tables = Self {
            input,
            count,
            duration,
            sizes,
            durations,
            composition_offsets,
            runs,
            chunks,
        };
        tables.check_chunks(&runs_record, &chunks_record, chunk_count, descriptions)?;
        Ok(tables)
    }

    /// Checks that the runs cover every chunk and hold every sample, and that
    /// every chunk lies in the file.
    fn check_chunks(
        &self,
        runs: &BoxRecord,
        chunks: &BoxRecord,
        chunk_count: u32,
        descriptions: usize,
    ) -> Result<()> {
        let mut sample = 0_u32;
        let mut chunk = 0_u32;
        for (index, run) in self.runs.iter().map(Run::new).enumerate() {
            if run.first_chunk.checked_sub(1) != Some(chunk) {
                return Err(at(runs, "the first run must start with the first chunk"));
            }
            let end = self.run_end(index, chunk_count);
            if end <= chunk || end > chunk_count {
                return Err(at(runs, "runs must be in order and of chunks that exist"));
            }
            if usize::try_from(run.description).map_or(true, |d| d == 0 || d > descriptions) {
                return Err(at(runs, "a run names a sample entry that does not exist"));
            }
            if run.samples_per_chunk == 0 {
                return Err(at(runs, "a chunk must hold a sample"));
            }
            while chunk < end {
                let next = sample
                    .checked_add(run.samples_per_chunk)
                    .filter(|next| *next <= self.count)
                    .ok_or_else(|| at(runs, "the chunks hold more samples than there are"))?;
                let bytes = self.sizes.sum(sample, run.samples_per_chunk);
                let in_file = self
                    .chunks
                    .get(chunk)
                    .and_then(|offset| offset.checked_add(bytes))
                    .is_some_and(|end| end <= self.input.len() as u64);
                if !in_file {
                    return Err(at(
                        chunks,
                        format!("chunk {} is not wholly in the file", chunk + 1),
                    ));
                }
                sample = next;
                chunk += 1;
            }
        }
        if chunk != chunk_count || sample != self.count {
            return Err(at(runs, "the chunks do not hold every sample"));
        }
        Ok(())
    }

    /// One past the last chunk of a run, with chunks counted from zero.
    fn run_end(&self, run: usize, chunk_count: u32) -> u32 {
        self.runs.get(run + 1).map_or(chunk_count, |next| {
            Run::new(next).first_chunk.saturating_sub(1)
        })
    }

    pub(super) fn sample_count(self) -> u32 {
        self.count
    }

    pub(super) fn duration(self) -> u64 {
        self.duration
    }

    /// The sample that covers a composition time, or `None` for a time before
    /// the first or after the last.
    ///
    /// Samples that are next to each other and have one duration and one
    /// offset cover a single stretch of time, so the work is linear in the
    /// lengths of the tables and not in the number of samples.
    /// `time` counts whole media units and `fractional` means the instant
    /// falls strictly between that count and the next.
    pub(super) fn index_at(self, time: u64, fractional: bool) -> Result<Option<u32>> {
        let mut whole = [0; 8];
        whole[..4].copy_from_slice(&self.count.to_be_bytes());
        let mut offsets = RunLengths::new(
            self.composition_offsets
                .unwrap_or(core::slice::from_ref(&whole)),
        );
        let mut durations = RunLengths::new(self.durations);
        let mut index = 0;
        let mut decode_time = 0;
        let mut found = None;
        let (mut earliest, mut latest) = (u64::MAX, 0);
        while let (Some((alike, duration)), Some((shifted, offset))) =
            (durations.run(), offsets.run())
        {
            let samples = alike.min(shifted);
            offsets.skip(samples);
            let length = durations.skip(samples);
            let start = decode_time + u64::from(offset);
            let end = start + length;
            let at_start = time == start && !fractional;
            if duration == 0 && time >= start && !at_start {
                return Err(refused_type(
                    DECODING_TIMES,
                    "when the last sample ends is not stated",
                ));
            }
            if at_start || (start..end).contains(&time) {
                let passed = (time - start).checked_div(u64::from(duration)).unwrap_or(0);
                // Less than `samples`, since `time` is before `end`.
                if found.replace(index + passed as u32).is_some() {
                    return Err(refused_type(
                        COMPOSITION_OFFSETS,
                        "two samples are composed at this time",
                    ));
                }
            }
            earliest = earliest.min(start);
            latest = latest.max(end);
            index += samples;
            decode_time += length;
        }
        if found.is_none() && (earliest..latest).contains(&time) {
            return Err(refused_type(
                COMPOSITION_OFFSETS,
                "no sample is composed at this time, which is between two",
            ));
        }
        Ok(found)
    }

    /// The samples from `index`.
    pub(super) fn samples_from(self, index: u32) -> Samples<'a> {
        let index = index.min(self.count);
        let mut samples = Samples {
            tables: self,
            next: index,
            run: 0,
            chunk: 0,
            in_chunk: 0,
            bytes_in_chunk: 0,
            durations: RunLengths::new(self.durations),
            decode_time: 0,
            composition_offsets: self.composition_offsets.map(RunLengths::new),
        };
        samples.decode_time = samples.durations.skip(index);
        if let Some(offsets) = &mut samples.composition_offsets {
            offsets.skip(index);
        }
        if index < self.count {
            samples.seek_chunk(index);
        }
        samples
    }
}

/// The count that starts a table, and its entries.
fn counted<'a, const N: usize>(
    input: &'a [u8],
    record: &BoxRecord,
) -> Result<(u32, &'a [[u8; N]])> {
    let (_, _, mut fields) = full_box(input, record, 0)?;
    let count = fields.u32()?;
    Ok((count, fields.table(count)?))
}

fn read_sizes<'a>(input: &'a [u8], record: &BoxRecord) -> Result<(u32, Sizes<'a>)> {
    let (_, _, mut fields) = full_box(input, record, 0)?;
    let constant = fields.u32()?;
    let count = fields.u32()?;
    let sizes = match constant {
        0 => Sizes::Bits32(fields.table(count)?),
        size => Sizes::Constant(size),
    };
    Ok((count, sizes))
}

fn read_compact_sizes<'a>(input: &'a [u8], record: &BoxRecord) -> Result<(u32, Sizes<'a>)> {
    let (_, _, mut fields): (_, _, Fields<'a>) = full_box(input, record, 0)?;
    fields.take::<3>()?;
    let bits = fields.u8()?;
    let count = fields.u32()?;
    let bytes = |entries: u32, fields: &mut Fields<'a>| {
        fields.table::<1>(entries).map(<[[u8; 1]]>::as_flattened)
    };
    let sizes = match bits {
        4 => Sizes::Bits4(bytes(count.div_ceil(2), &mut fields)?),
        8 => Sizes::Bits8(bytes(count, &mut fields)?),
        16 => Sizes::Bits16(fields.table(count)?),
        _ => return Err(at(record, "a compact size must have 4, 8 or 16 bits")),
    };
    Ok((count, sizes))
}

/// The table of durations, and their sum.
fn read_durations<'a>(
    input: &'a [u8],
    record: &BoxRecord,
    samples: u32,
) -> Result<(&'a [[u8; 8]], u64)> {
    let (_, table) = counted(input, record)?;
    let mut covered = 0_u32;
    // Fewer than 2^32 samples of fewer than 2^32 units each, so neither this
    // sum nor it with a 32-bit composition offset overflows.
    let mut duration = 0_u64;
    for (count, each) in table.iter().map(pair) {
        covered = add_samples(record, covered, count, samples)?;
        if each == 0 && count != 0 && (count != 1 || covered != samples) {
            return Err(at(record, "only the last sample may have no duration"));
        }
        duration += u64::from(count) * u64::from(each);
    }
    if covered != samples {
        return Err(at(record, "the table does not cover every sample"));
    }
    Ok((table, duration))
}

fn read_composition_offsets<'a>(
    input: &'a [u8],
    record: &BoxRecord,
    samples: u32,
) -> Result<&'a [[u8; 8]]> {
    let (version, _, _) = full_box(input, record, 1)?;
    if version == 1 {
        return Err(refused(record, "signed composition offsets are not read"));
    }
    let (_, table) = counted(input, record)?;
    let covered = table.iter().map(pair).try_fold(0, |covered, (count, _)| {
        add_samples(record, covered, count, samples)
    })?;
    if covered != samples {
        return Err(at(record, "the table does not cover every sample"));
    }
    Ok(table)
}

fn add_samples(record: &BoxRecord, covered: u32, count: u32, samples: u32) -> Result<u32> {
    covered
        .checked_add(count)
        .filter(|covered| *covered <= samples)
        .ok_or_else(|| at(record, "the table covers more samples than there are"))
}

/// A place in a table of run-length entries.
#[derive(Debug, Clone)]
struct RunLengths<'a> {
    entries: &'a [[u8; 8]],
    /// How many samples of the first entry have been taken.
    taken: u32,
}

impl<'a> RunLengths<'a> {
    fn new(entries: &'a [[u8; 8]]) -> Self {
        Self { entries, taken: 0 }
    }

    /// The value for the next sample.
    fn next(&mut self) -> Option<u32> {
        let (_, value) = self.run()?;
        self.taken += 1;
        Some(value)
    }

    /// How many samples are next that have one value, and the value.
    fn run(&mut self) -> Option<(u32, u32)> {
        loop {
            let (entry, rest) = self.entries.split_first()?;
            let (count, value) = pair(entry);
            if self.taken < count {
                return Some((count - self.taken, value));
            }
            self.entries = rest;
            self.taken = 0;
        }
    }

    /// Passes over `samples` samples and returns the sum of their values.
    fn skip(&mut self, mut samples: u32) -> u64 {
        let mut sum = 0;
        while let Some((entry, rest)) = self.entries.split_first() {
            let (count, value) = pair(entry);
            let step = samples.min(count - self.taken);
            sum += u64::from(step) * u64::from(value);
            samples -= step;
            self.taken += step;
            if samples == 0 {
                break;
            }
            self.entries = rest;
            self.taken = 0;
        }
        sum
    }
}

/// The samples of a track in decoding order.
#[derive(Debug, Clone)]
pub struct Samples<'a> {
    tables: SampleTables<'a>,
    next: u32,
    run: usize,
    /// The chunk of the next sample, counted from zero, unless `in_chunk` has
    /// reached the end of it.
    chunk: u32,
    /// How many samples of the chunk come before the next.
    in_chunk: u32,
    /// How many bytes they have.
    bytes_in_chunk: u64,
    durations: RunLengths<'a>,
    decode_time: u64,
    composition_offsets: Option<RunLengths<'a>>,
}

impl<'a> Samples<'a> {
    /// Goes to the chunk of a sample that exists.
    fn seek_chunk(&mut self, index: u32) {
        let mut before = u64::from(index);
        for (number, run) in self.tables.runs.iter().map(Run::new).enumerate() {
            self.run = number;
            let first = run.first_chunk - 1;
            let samples = self
                .tables
                .runs
                .get(number + 1)
                .map(|next| Run::new(next).first_chunk - 1 - first)
                .map(|chunks| u64::from(chunks) * u64::from(run.samples_per_chunk));
            if let Some(samples) = samples
                && before >= samples
            {
                before -= samples;
                continue;
            }
            // `before` is less than 2^32, since it started as an index.
            let before = before as u32;
            self.chunk = first + before / run.samples_per_chunk;
            self.in_chunk = before % run.samples_per_chunk;
            break;
        }
        self.bytes_in_chunk = self.tables.sizes.sum(index - self.in_chunk, self.in_chunk);
    }

    fn advance(&mut self) -> Option<Sample<'a>> {
        if self.next >= self.tables.count {
            return None;
        }
        let mut run = Run::new(self.tables.runs.get(self.run)?);
        if self.in_chunk == run.samples_per_chunk {
            self.chunk += 1;
            self.in_chunk = 0;
            self.bytes_in_chunk = 0;
            if let Some(next) = self.tables.runs.get(self.run + 1).map(Run::new)
                && next.first_chunk - 1 == self.chunk
            {
                self.run += 1;
                run = next;
            }
        }
        let size = self.tables.sizes.get(self.next)?;
        let offset = self.tables.chunks.get(self.chunk)? + self.bytes_in_chunk;
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(size).ok()?)?;
        let duration = self.durations.next()?;
        let composition_offset = match &mut self.composition_offsets {
            Some(offsets) => offsets.next()?,
            None => 0,
        };
        let sample = Sample {
            index: self.next,
            offset,
            data: self.tables.input.get(start..end)?,
            description: usize::try_from(run.description - 1).ok()?,
            decode_time: self.decode_time,
            duration,
            composition_time: self.decode_time + u64::from(composition_offset),
        };
        self.next += 1;
        self.in_chunk += 1;
        self.bytes_in_chunk += u64::from(size);
        self.decode_time += u64::from(duration);
        Some(sample)
    }
}

impl<'a> Iterator for Samples<'a> {
    type Item = Sample<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.advance();
        // The tables were checked against each other when they were read.
        debug_assert!(sample.is_some() || self.next == self.tables.count);
        sample
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = usize::try_from(self.tables.count - self.next).ok();
        (left.unwrap_or(usize::MAX), left)
    }
}

/// The frames of a track in decoding order. A damaged frame is an error for
/// that frame alone.
#[derive(Debug, Clone)]
pub struct Frames<'t, 'a> {
    samples: Samples<'a>,
    descriptions: &'t [VideoDescription<'a>],
}

impl<'t, 'a> Frames<'t, 'a> {
    pub(super) fn new(samples: Samples<'a>, descriptions: &'t [VideoDescription<'a>]) -> Self {
        Self {
            samples,
            descriptions,
        }
    }

    /// Finds the codestreams in a sample (Part 3, 6.1.1, pages 10 and 11).
    fn frame(&self, sample: Sample<'a>) -> Result<Frame<'a>> {
        let description = match self.descriptions.get(sample.description) {
            Some(VideoDescription::MotionJpeg2000(description)) => description,
            Some(VideoDescription::Other(format)) => {
                return Err(refused_type(
                    *format,
                    "samples of this format are not Motion JPEG 2000",
                ));
            }
            None => {
                return Err(invalid(
                    None,
                    Some(SAMPLES_TO_CHUNKS),
                    "a sample names a sample entry that does not exist",
                ));
            }
        };
        let input = self.samples.tables.input;
        // The offset is of a slice that was taken, so it fits a `usize`.
        let start = sample.offset as usize;
        let mut found = [None; 2];
        let mut count = 0;
        for record in Boxes::sample(input, start, sample.data.len())? {
            let record = record?;
            if record.box_type != boxes::CONTIGUOUS_CODESTREAM {
                continue;
            }
            if let Some(slot) = found.get_mut(count) {
                *slot = input
                    .get(record.data_offset..record.end_offset()?)
                    .map(|body| Codestream {
                        prefix: description.prefix,
                        body,
                    });
            }
            count += 1;
        }
        let expected = match description.fields {
            FieldCoding::Whole => 1,
            FieldCoding::TwoFields(_) => 2,
        };
        match found {
            [Some(first), second] if count == expected => Ok(Frame {
                sample,
                first,
                second,
            }),
            _ => Err(invalid(
                Some(start),
                Some(boxes::CONTIGUOUS_CODESTREAM),
                format!(
                    "sample {} has {count} codestreams and its sample entry says {expected}",
                    sample.index
                ),
            )),
        }
    }
}

impl<'a> Iterator for Frames<'_, 'a> {
    type Item = Result<Frame<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        self.samples.next().map(|sample| self.frame(sample))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.samples.size_hint()
    }
}
