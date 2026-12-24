//! From the window that a client asks for to one that a codestream has.
use crate::{FrameSize, Query, Round};

/// The image on the reference grid of its codestream, from `SIZ`: the first
/// column and row, and one past the last.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageArea {
    pub start: [u32; 2],
    pub end: [u32; 2],
}
/// The resolution of a codestream, and the region of it, that serve a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    /// How often the image is halved. It can be more than the wavelet levels
    /// of the codestream, whose lowest resolution then serves.
    pub reduce: u32,
    /// The whole image at that resolution.
    pub frame: [u64; 2],
    /// The region, from the corner of the image and within it. A size of 0 on
    /// either side is a region without samples.
    pub offset: [u64; 2],
    pub size: [u64; 2],
    /// The corner of the image on the reduced reference grid.
    origin: [u64; 2],
}
impl ImageArea {
    fn frame(&self, reduce: u32) -> ([u64; 2], [u64; 2]) {
        let at = |value: u32| u64::from(value).div_ceil(1 << reduce);
        let origin = self.start.map(at);
        let end = self.end.map(at);
        (origin, [0, 1].map(|axis| end[axis] - origin[axis]))
    }
}
impl Window {
    /// The window for a request with `fsiz`. None when the image has no area.
    pub fn choose(
        area: ImageArea,
        frame: FrameSize,
        roff: Option<[u64; 2]>,
        rsiz: Option<[u64; 2]>,
    ) -> Option<Self> {
        if [0, 1]
            .iter()
            .any(|&axis| area.end[axis] <= area.start[axis])
        {
            return None;
        }
        let [width, height] = frame.size;
        // From the largest to the smallest that has any samples.
        let sizes = (0..=32)
            .map(|reduce| (reduce, area.frame(reduce).1))
            .take_while(|(_, size)| !size.contains(&0));
        let reduce = match frame.round {
            Round::Down => sizes
                .clone()
                .find(|(_, [w, h])| *w <= width && *h <= height)
                .or(sizes.last()),
            Round::Up => sizes
                .clone()
                .take_while(|(_, [w, h])| *w >= width && *h >= height)
                .last()
                .or(sizes.clone().next()),
            // The first of two that are as near is the larger.
            Round::Closest => sizes.min_by_key(|(_, [w, h])| {
                (u128::from(*w) * u128::from(*h)).abs_diff(u128::from(width) * u128::from(height))
            }),
        }?
        .0;
        let (origin, whole) = area.frame(reduce);
        let mut window = Self {
            reduce,
            frame: whole,
            offset: [0; 2],
            size: [0; 2],
            origin,
        };
        for axis in 0..2 {
            let asked = u128::from(frame.size[axis]);
            let there = u128::from(whole[axis]);
            let start = u128::from(roff.map_or(0, |roff| roff[axis]));
            let end = match rsiz {
                Some(rsiz) if rsiz[axis] == 0 => start,
                Some(rsiz) => start + u128::from(rsiz[axis]),
                None => asked,
            };
            if end > start {
                // Here `asked` is not 0 unless `rsiz` reaches past a frame of
                // no size, which has no samples either.
                let from = (start * there)
                    .checked_div(asked)
                    .unwrap_or(there)
                    .min(there);
                let to = if asked == 0 {
                    there
                } else {
                    (end * there).div_ceil(asked).min(there)
                };
                window.offset[axis] = from as u64;
                window.size[axis] = (to - from) as u64;
            }
        }
        if window.size.contains(&0) {
            window.size = [0; 2];
        }
        Some(window)
    }
    /// The window of a request, or None when it asks for no part of the image:
    /// it has no `fsiz`, or wants metadata alone.
    pub fn for_query(area: ImageArea, query: &Query) -> Option<Self> {
        if query.metareq.as_ref().is_some_and(|request| request.only) {
            return None;
        }
        Self::choose(area, query.fsiz?, query.roff, query.rsiz)
    }
    pub fn is_empty(&self) -> bool {
        self.size.contains(&0)
    }
    /// The region on the reference grid of the codestream, reduced as often as
    /// the image: first column and row, and one past the last.
    pub fn on_grid(&self) -> ([u64; 2], [u64; 2]) {
        let start = [0, 1].map(|axis| self.origin[axis] + self.offset[axis]);
        (start, [0, 1].map(|axis| start[axis] + self.size[axis]))
    }
}
