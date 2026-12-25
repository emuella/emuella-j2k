//! What a track shows at a time of its movie (Part 12, 8.6.5 and 8.6.6, pages
//! 65 to 68).

use super::{EDIT_LIST, EditContent, Sample, Track, refused_type};
use crate::Result;
use core::num::NonZeroU32;

/// The sample that a track shows at a time of its movie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Presented<'a> {
    /// Which of the track's edits is in force, counted from zero, or `None`
    /// where the track has no edit list.
    pub edit: Option<usize>,
    /// The composition time that is reached, in units of the media's timescale
    /// and rounded down. It is within the sample, and says how far.
    pub media_time: u64,
    /// The sample.
    pub sample: Sample<'a>,
}

impl<'a> Track<'a> {
    /// The sample that the track shows `time / timescale` seconds after the
    /// movie starts, or `None` where there is none.
    ///
    /// There is none before the media starts, in an empty edit, or after the
    /// last edit. There is also none where an edit reaches a time that no
    /// sample covers, and what a player then shows is not defined.
    ///
    /// Without an edit list, the media starts with the movie. A sample covers
    /// the times from its composition time for as long as its duration. The
    /// work is linear in the edits and the sample tables, and no arithmetic is
    /// rounded but the result.
    ///
    /// # Errors
    ///
    /// [`crate::ContainerError::Unsupported`] where the file can be read in two
    /// ways: `elst` for a time after a last edit without a duration, and `ctts`
    /// or `stts` where samples overlap, leave a gap between them, or end with
    /// one that has no duration. A track whose samples are not read is refused
    /// by the name of its format.
    pub fn sample_at(&self, time: u64, timescale: NonZeroU32) -> Result<Option<Presented<'a>>> {
        let tables = self.tables.ok_or_else(|| self.refusal())?;
        // Times are counted in units of which the caller's timescale and the
        // movie's both have a whole number. The largest product below is of
        // 64, 32 and 32 bits.
        let caller = u128::from(timescale.get());
        let movie = u128::from(self.movie_timescale);
        let now = u128::from(time) * movie;

        let (edit, first, elapsed) = if self.edits.is_empty() {
            (None, 0, now)
        } else {
            let mut start = 0;
            let mut current = None;
            for (index, edit) in self.edits.iter().enumerate() {
                let end = start + u128::from(edit.duration) * caller;
                if now < end {
                    current = Some((index, edit.content));
                    break;
                }
                start = end;
            }
            match current {
                Some((_, EditContent::Empty)) => return Ok(None),
                Some((index, EditContent::Media(first))) => (Some(index), first, now - start),
                Some((index, EditContent::Dwell(at))) => (Some(index), at, 0),
                None if self.edits.last().is_some_and(|edit| edit.duration == 0) => {
                    return Err(refused_type(
                        EDIT_LIST,
                        "when the last edit ends is not stated",
                    ));
                }
                None => return Ok(None),
            }
        };
        // All sample boundaries are integral. The quotient and whether a
        // fraction remains therefore give exact comparisons with every one.
        let scaled = elapsed * u128::from(self.timescale);
        let unit = caller * movie;
        let whole = u128::from(first) + scaled / unit;
        // Even with an offset, every boundary is strictly below u64::MAX.
        // Later times still need the check for an unknown final duration.
        let media_time = u64::try_from(whole).unwrap_or(u64::MAX);
        let Some(index) = tables.index_at(media_time, !scaled.is_multiple_of(unit))? else {
            return Ok(None);
        };
        Ok(tables.samples_from(index).next().map(|sample| Presented {
            edit,
            media_time,
            sample,
        }))
    }
}
