//! Arbitrary decomposition (ISO/IEC 15444-2:2021 Annex F), resolved from the
//! DFS and ADS marker segments and the COD and COC segments that name them.
//!
//! [`Decompositions`] keeps the signalled strings, with the precedence of
//! coding styles, so its storage follows the marker segments. A few bytes can
//! describe 1537 sub-bands, so a [`Decomposition`] lists them only for the
//! tile-components at hand, and components of a tile that share a structure
//! share the list.
//!
//! The coefficients keep the layout that Part 1 decoding uses: each split
//! leaves its low part at the left or top of the rectangle that it splits, in
//! the plane of the tile-component. The readings chosen where Annex F leaves
//! a choice are recorded in `docs/part2-arbitrary-decomposition.md`.

use crate::{HeaderItems, HeaderList, HeaderMap};
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::super::{
    CodestreamError, CodingStyleMarker, Marker, MarkerSegment, PacketSubbandKind, Part1GridRect,
    Result, SizMarker, UnsupportedConstruct, coding_style_subband_count, invalid, unsupported,
};
use super::segments::{self, ADS, Context, DFS, Fields, Part2SegmentContent};
use super::{ARBITRARY_DECOMPOSITION_RSIZ_BIT, PART2_RSIZ_BIT};

/// Most sub-levels in one decomposition level: theta is a two-bit element.
const MAX_DEPTH: usize = 3;
/// Most decomposition levels, as in Part 1.
const MAX_LEVELS: usize = 32;
/// Sub-bands that the resolution of one codestream's headers may count. Each
/// structure is counted for every tile-component that uses it, and a few
/// bytes can give each tile a structure of its own.
const MAX_COUNTED_SUBBANDS: u64 = 1 << 25;

/// How one split divides a band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Split {
    /// Into LL, HL, LH and HH.
    Joint,
    /// Into LX and HX: each row is split and columns stand.
    Horizontal,
    /// Into XL and XH: each column is split and rows stand.
    Vertical,
}

impl Split {
    /// The split that a non-zero element selects.
    fn new(element: u8) -> Option<Self> {
        Some(match element {
            1 => Self::Joint,
            2 => Self::Horizontal,
            3 => Self::Vertical,
            _ => return None,
        })
    }

    fn children(self) -> u8 {
        if self == Self::Joint { 4 } else { 2 }
    }

    pub(crate) fn horizontal(self) -> bool {
        self != Self::Vertical
    }

    pub(crate) fn vertical(self) -> bool {
        self != Self::Horizontal
    }

    /// Whether the part with index `child` is the high one across, and down.
    fn high(self, child: u8) -> (bool, bool) {
        match self {
            Self::Joint => (child & 1 != 0, child & 2 != 0),
            Self::Horizontal => (child != 0, false),
            Self::Vertical => (false, child != 0),
        }
    }
}

/// The splits that lead from the band of a resolution level to a band inside
/// that level, with the part taken at each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Path {
    steps: [(Split, u8); MAX_DEPTH],
    len: u8,
}

impl Path {
    pub(crate) const ROOT: Self = Self {
        steps: [(Split::Joint, 0); MAX_DEPTH],
        len: 0,
    };

    fn child(mut self, split: Split, child: u8) -> Option<Self> {
        *self.steps.get_mut(usize::from(self.len))? = (split, child);
        self.len += 1;
        Some(self)
    }

    fn steps(&self) -> &[(Split, u8)] {
        &self.steps[..usize::from(self.len)]
    }

    /// The splits across and down.
    pub(crate) fn depths(&self) -> (u8, u8) {
        self.steps().iter().fold((0, 0), |(x, y), (split, _)| {
            (
                x + u8::from(split.horizontal()),
                y + u8::from(split.vertical()),
            )
        })
    }

    /// The part of `bounds` that belongs to the band, in its own coordinates,
    /// and where its first sample lies in the layout of `bounds`.
    pub(crate) fn project(&self, bounds: Part1GridRect) -> (Part1GridRect, u64, u64) {
        let axis = |start: u64, end: u64, divided: bool, high: bool| match (divided, high) {
            (false, _) => (start, end, 0),
            (true, false) => (start.div_ceil(2), end.div_ceil(2), 0),
            (true, true) => {
                let low = end.div_ceil(2).saturating_sub(start.div_ceil(2));
                (start / 2, end / 2, low)
            }
        };
        self.steps()
            .iter()
            .fold((bounds, 0, 0), |(rect, x, y), (split, child)| {
                let (high_x, high_y) = split.high(*child);
                let (x0, x1, skip_x) = axis(rect.x0, rect.x1, split.horizontal(), high_x);
                let (y0, y1, skip_y) = axis(rect.y0, rect.y1, split.vertical(), high_y);
                (Part1GridRect { x0, y0, x1, y1 }, x + skip_x, y + skip_y)
            })
    }

    /// The base two logarithm of the gain of the band: that of each split's
    /// part, multiplied along the path.
    pub(crate) fn log2_gain(&self) -> u8 {
        self.steps().iter().fold(0, |gain, (split, child)| {
            let (high_x, high_y) = split.high(*child);
            gain + u8::from(high_x) + u8::from(high_y)
        })
    }

    /// The Part 1 orientation whose zero coding contexts the band uses: the
    /// one that the first split gives (Table F.1).
    fn kind(&self) -> PacketSubbandKind {
        match self.steps().first() {
            None => PacketSubbandKind::LowLow,
            Some((split, child)) => match split.high(*child) {
                (true, true) => PacketSubbandKind::HighHigh,
                (true, false) => PacketSubbandKind::HighLow,
                (false, true) => PacketSubbandKind::LowHigh,
                (false, false) => PacketSubbandKind::LowLow,
            },
        }
    }
}

/// One coded sub-band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Band {
    pub(crate) resolution: u8,
    pub(crate) path: Path,
    /// Twice n_b, the levels between the band and the tile-component, where a
    /// split in one direction counts half a level (Table F.2).
    half_levels: u8,
}

impl Band {
    pub(crate) fn kind(&self) -> PacketSubbandKind {
        self.path.kind()
    }

    pub(crate) fn log2_gain(&self) -> u8 {
        self.path.log2_gain()
    }
}

/// A band that synthesis builds from the parts of its split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Node {
    pub(crate) resolution: u8,
    pub(crate) path: Path,
    pub(crate) split: Split,
}

/// The sub-bands of a tile-component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decomposition {
    /// The split between each resolution level and the next, from the
    /// highest resolution level.
    levels: Vec<Split>,
    /// In the order of packets and of quantisation steps.
    bands: Vec<Band>,
    /// The index of the first band of each resolution level, and the end.
    starts: Vec<u16>,
    /// In an order of synthesis: from the lowest resolution level, and a band
    /// after its parts.
    nodes: Vec<Node>,
    /// Why no quantisation steps can be derived, if they cannot.
    underivable: Option<&'static str>,
}

impl Decomposition {
    /// The bands of `resolution`, with the index of the first of them.
    pub(crate) fn bands_of(&self, resolution: u8) -> (usize, &[Band]) {
        let position = |index: usize| self.starts.get(index).copied().map_or(0, usize::from);
        let start = position(usize::from(resolution));
        let end = position(usize::from(resolution) + 1);
        (start, self.bands.get(start..end).unwrap_or(&[]))
    }

    pub(crate) fn bands(&self) -> &[Band] {
        &self.bands
    }

    /// Bytes that the lists allocate.
    fn bytes(&self) -> u64 {
        fn held<T>(values: &Vec<T>) -> u64 {
            crate::packet_state::allocation(values.capacity() as u64, size_of::<T>() as u64)
        }
        held(&self.levels) + held(&self.bands) + held(&self.starts) + held(&self.nodes)
    }

    /// The splits that yield the resolution levels up to `resolution`.
    pub(crate) fn nodes(&self, resolution: u8) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .take_while(move |node| node.resolution <= resolution)
    }

    /// The splits across and down in the first `levels` levels
    /// (Figure F.3).
    pub(crate) fn depths(&self, levels: u8) -> (u8, u8) {
        self.levels
            .iter()
            .take(usize::from(levels))
            .fold((0, 0), |(x, y), split| {
                (
                    x + u8::from(split.horizontal()),
                    y + u8::from(split.vertical()),
                )
            })
    }

    /// Levels that a reduction can discard while it scales both directions
    /// alike: the joint ones from the highest resolution level down.
    pub(crate) fn reducible_levels(&self) -> u8 {
        self.levels
            .iter()
            .take_while(|split| **split == Split::Joint)
            .count() as u8
    }

    /// Why Equation E-5 derives no step for a sub-band, if it does not: a band
    /// can be an odd number of half levels deep, and the lowest band less than
    /// N_L levels deep.
    fn underivable(&self) -> Option<&'static str> {
        let lowest = self.levels.len() * 2;
        if self.bands.first().map(|band| usize::from(band.half_levels)) != Some(lowest) {
            return Some(
                "derived quantisation is not defined where a decomposition level splits one direction",
            );
        }
        self.bands
            .iter()
            .any(|band| band.half_levels % 2 != 0)
            .then_some("derived quantisation is not defined for a sub-band that an odd number of sub-levels split in one direction")
    }

    /// The exponent that Equation E-5 derives for a band from the signalled
    /// `exponent`, or why it derives none. A packet asks this for each of its
    /// sub-bands, so an answer visits no other band.
    pub(crate) fn derived_exponents(
        &self,
        exponent: u8,
    ) -> core::result::Result<impl Fn(&Band) -> u8, &'static str> {
        let levels = self.levels.len();
        // A step past the range leaves no magnitude bit-planes, or more than
        // any coefficient store has, as in Part 1.
        let derive = move |band: &Band| {
            (usize::from(exponent) + usize::from(band.half_levels / 2))
                .saturating_sub(levels)
                .try_into()
                .unwrap_or(u8::MAX)
        };
        self.underivable.map_or(Ok(derive), Err)
    }

    /// Bytes that the lists hold.
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(self.levels.as_slice())
            + size_of_val(self.bands.as_slice())
            + size_of_val(self.starts.as_slice())
            + size_of_val(self.nodes.as_slice())
    }
}

/// The structure that a tile-component's coding style names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Structure<'a> {
    levels: Levels<'a>,
    sub_levels: Option<&'a SubLevels>,
}

/// The first split of each level: joint in all of this many levels, or by the
/// elements d_R of a DFS marker segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Levels<'a> {
    Dyadic(u8),
    Downsampled(&'a [u8]),
}

/// The strings of an ADS marker segment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SubLevels {
    /// d_theta: the greatest depth of each level.
    depths: Vec<u8>,
    /// d_S: the splits below the first of each level.
    splits: Vec<u8>,
}

/// The reader of d_S (Figures F.11 and F.13).
struct Splits<'a> {
    elements: &'a [u8],
    next: usize,
    read: usize,
}

impl Splits<'_> {
    /// The next element: none ends the band, and an absent string splits
    /// every band both ways to the full depth (F.2.5).
    fn element(&mut self) -> Result<Option<Split>> {
        if self.elements.is_empty() {
            return Ok(Some(Split::Joint));
        }
        let element = *self.elements.get(self.next).ok_or_else(|| {
            invalid(
                None,
                Some(ADS),
                "the decomposition structure ends inside a decomposition level",
            )
        })?;
        self.next += 1;
        self.read = self.read.max(self.next);
        Ok(Split::new(element))
    }
}

impl<'a> Structure<'a> {
    pub(crate) fn level_count(&self) -> u8 {
        match self.levels {
            Levels::Dyadic(levels) => levels,
            Levels::Downsampled(splits) => splits.len() as u8,
        }
    }

    fn split(&self, level: usize) -> Result<Split> {
        match self.levels {
            Levels::Dyadic(_) => Some(Split::Joint),
            Levels::Downsampled(splits) => splits.get(level).copied().and_then(Split::new),
        }
        .ok_or_else(|| {
            invalid(
                None,
                Some(DFS),
                "a downsampling element selects no split of its decomposition level",
            )
        })
    }

    /// theta of `level`, which counts from zero.
    fn depth(&self, level: usize) -> Result<u8> {
        let Some(sub_levels) = self.sub_levels else {
            return Ok(1);
        };
        let depth = sub_levels
            .depths
            .get(level)
            .or(sub_levels.depths.last())
            .copied()
            .unwrap_or(1);
        if depth == 0 {
            return Err(unsupported(
                None,
                Some(ADS),
                UnsupportedConstruct::Part2Capabilities,
                "a decomposition level without sub-levels has no defined structure",
            ));
        }
        Ok(depth)
    }

    /// [`Decomposition::reducible_levels`] of the structure.
    pub(crate) fn reducible_levels(&self) -> u8 {
        match self.levels {
            Levels::Dyadic(levels) => levels,
            Levels::Downsampled(splits) => splits
                .iter()
                .take_while(|split| Split::new(**split) == Some(Split::Joint))
                .count() as u8,
        }
    }

    /// Visit the structure from the highest resolution level: the splits, each
    /// before those of its parts, and the coded bands, in the reverse of their
    /// order in packets.
    fn walk(&self, visit: &mut dyn FnMut(Visit)) -> Result<()> {
        let levels = self.level_count();
        let mut splits = Splits {
            elements: self
                .sub_levels
                .map_or(&[][..], |sub_levels| &sub_levels.splits),
            next: 0,
            read: 0,
        };
        for level in 0..levels {
            let first = splits.next;
            let mut walk = LevelWalk {
                resolution: levels - level,
                depth: self.depth(usize::from(level))?,
                splits: &mut splits,
                visit,
            };
            let split = self.split(usize::from(level))?;
            // The part with index zero is the next resolution level.
            walk.split(Path::ROOT, split, 1)?;
            if splits.next >= splits.elements.len() && level + 1 < levels {
                splits.next = first;
            }
        }
        if splits.read != splits.elements.len() {
            return Err(invalid(
                None,
                Some(ADS),
                "the decomposition structure has more elements than its levels use",
            ));
        }
        visit(Visit::Band(0, Path::ROOT));
        Ok(())
    }

    /// Coded sub-bands, which quantisation steps also number.
    pub(crate) fn subband_count(&self) -> Result<usize> {
        let mut count = 0;
        self.walk(&mut |visit| count += usize::from(matches!(visit, Visit::Band(..))))?;
        Ok(count)
    }

    fn build(&self) -> Result<Decomposition> {
        let levels = (0..usize::from(self.level_count()))
            .map(|level| self.split(level))
            .collect::<Result<Vec<_>>>()?;
        let mut decomposition = Decomposition {
            levels,
            bands: Vec::new(),
            starts: Vec::new(),
            nodes: Vec::new(),
            underivable: None,
        };
        let (mut bands, mut nodes) = (Vec::new(), Vec::new());
        self.walk(&mut |visit| match visit {
            Visit::Split(resolution, path, split) => nodes.push(Node {
                resolution,
                path,
                split,
            }),
            Visit::Band(resolution, path) => {
                let above = self.level_count() - resolution;
                let ((x, y), (dx, dy)) = (decomposition.depths(above), path.depths());
                bands.push(Band {
                    resolution,
                    path,
                    half_levels: x + y + dx + dy,
                });
            }
        })?;
        bands.reverse();
        nodes.reverse();
        for resolution in 0..=self.level_count() {
            let start = bands.partition_point(|band| band.resolution < resolution);
            decomposition.starts.push(start as u16);
        }
        decomposition.starts.push(bands.len() as u16);
        decomposition.bands = bands;
        decomposition.nodes = nodes;
        decomposition.underivable = decomposition.underivable();
        Ok(decomposition)
    }

    /// Check what `style`, whose level count is already that of the
    /// structure, and the structure require of each other.
    fn check(&self, style: &CodingStyleMarker) -> Result<()> {
        let levels = self.level_count();
        for resolution in 1..=levels {
            let level = usize::from(levels - resolution);
            let packed = if style.precincts_declared {
                style.precinct_exponents[usize::from(resolution)]
            } else {
                0xff
            };
            let (width, height) = (packed & 0x0f, packed >> 4);
            let depth = self.depth(level)?;
            if width < depth || height < depth {
                return Err(invalid(
                    None,
                    Some(Marker::Cod),
                    "a precinct exponent is less than the sub-levels of its resolution level",
                ));
            }
            // A direction that no split divides keeps the precinct's size,
            // where Part 1 halves it before it bounds a code-block (B-17 and
            // B-18). Annex F does not say which bound stands.
            let split = self.split(level)?;
            let undivided = |divided: bool, precinct: u8, block: u8| !divided && block >= precinct;
            if undivided(split.horizontal(), width, style.code_block_width_exponent)
                || undivided(split.vertical(), height, style.code_block_height_exponent)
            {
                return Err(unsupported(
                    None,
                    Some(Marker::Cod),
                    UnsupportedConstruct::Part2Capabilities,
                    "a code-block reaches its precinct's size in a direction that a decomposition level leaves whole",
                ));
            }
        }
        Ok(())
    }
}

/// What [`Structure::walk`] passes: a resolution level and a band in it.
enum Visit {
    Split(u8, Path, Split),
    Band(u8, Path),
}

struct LevelWalk<'a, 'b> {
    resolution: u8,
    depth: u8,
    splits: &'a mut Splits<'b>,
    visit: &'a mut dyn FnMut(Visit),
}

impl LevelWalk<'_, '_> {
    /// Split the band at `path`, and go on from its parts with an index of
    /// `first` or more, the highest first.
    fn split(&mut self, path: Path, split: Split, first: u8) -> Result<()> {
        (self.visit)(Visit::Split(self.resolution, path, split));
        for child in (first..split.children()).rev() {
            let part = path
                .child(split, child)
                .ok_or(CodestreamError::SizeOverflow)?;
            let below = if part.len < self.depth {
                self.splits.element()?
            } else {
                None
            };
            match below {
                Some(split) => self.split(part, split, 0)?,
                None => (self.visit)(Visit::Band(self.resolution, part)),
            }
        }
        Ok(())
    }
}

/// The decompositions that a codestream's coding styles name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decompositions {
    downsamplings: HeaderMap<u8, Vec<u8>>,
    main_default: MainLevels,
    main_components: HeaderMap<u16, MainLevels>,
    main_sub_levels: HeaderMap<u8, usize>,
    // Styles can share a definition without allocating a pointer per definition.
    sub_levels: Vec<SubLevels>,
    tiles: HeaderMap<u16, TileStyles>,
}

/// The decomposition of a main-header COD or COC: this many joint levels, or
/// the DFS marker segment with this index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainLevels {
    Dyadic(u8),
    Downsampled(u8),
}

/// The decompositions of one tile's COD and COC. One without sub-levels is
/// that of Part 1, whatever the main header holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TileStyles {
    default: Option<Option<usize>>,
    components: HeaderMap<u16, Option<usize>>,
}

/// Whether `rsiz` lets COD and COC name a DFS or ADS marker segment.
pub(crate) fn declared(rsiz: u16) -> bool {
    let declared = PART2_RSIZ_BIT | ARBITRARY_DECOMPOSITION_RSIZ_BIT;
    rsiz & declared == declared
}

/// `segment`, a COD or COC payload, with a plain level count in place of the
/// index of a DFS or ADS marker segment in its field at `field`, or `None`
/// when that field holds no index. The count is one less than the number of
/// precinct sizes that follow the four fields after it, when bit 0 of the
/// style at `style` says that there are any, and zero otherwise.
/// [`Decompositions`] knows the true one.
pub(crate) fn with_level_count(
    segment: &[u8],
    style: usize,
    field: usize,
) -> Result<Option<Vec<u8>>> {
    let (Some(&index), Some(&flags)) = (segment.get(field), segment.get(style)) else {
        return Ok(None);
    };
    if index <= 0x80 {
        return Ok(None);
    }
    let sized = flags & 1 != 0;
    let sizes = segment.len().saturating_sub(field + 5);
    let mut segment = segment.iter().copied().collect_header()?;
    segment[field] = if sized {
        u8::try_from(sizes.saturating_sub(1)).unwrap_or(u8::MAX)
    } else {
        0
    };
    Ok(Some(segment))
}

impl Decompositions {
    /// The decompositions that `markers` of `input` give, or `None` when
    /// every coding style has a plain level count.
    pub(crate) fn resolve(
        input: &[u8],
        siz: &SizMarker,
        markers: &[MarkerSegment],
    ) -> Result<Option<Self>> {
        if !declared(siz.capabilities)
            || !markers
                .iter()
                .any(|segment| matches!(segment.marker, DFS | ADS))
        {
            return Ok(None);
        }
        let payload = |segment: &MarkerSegment| {
            segment
                .data_offset
                .checked_add(segment.data_len)
                .and_then(|end| input.get(segment.data_offset..end))
                .ok_or(CodestreamError::SizeOverflow)
        };
        let context = Context {
            rsiz: siz.capabilities,
            ccap2: 0,
            siz,
        };
        let main_end = markers
            .iter()
            .position(|segment| segment.marker == Marker::Sot)
            .unwrap_or(markers.len());
        let (main, mut rest) = markers.split_at(main_end);
        let mut resolved = Self {
            downsamplings: HeaderMap::default(),
            main_default: MainLevels::Dyadic(0),
            main_components: HeaderMap::default(),
            main_sub_levels: HeaderMap::default(),
            sub_levels: Vec::new(),
            tiles: HeaderMap::default(),
        };
        for segment in main {
            let content = match segment.marker {
                DFS | ADS => segments::parse(
                    &mut Fields::new(segment.marker, segment.offset, payload(segment)?),
                    &context,
                )?,
                _ => continue,
            };
            match content {
                Part2SegmentContent::DownsamplingStyle { index, sub_levels } => {
                    resolved.downsamplings.set(index, sub_levels)?;
                }
                Part2SegmentContent::DecompositionStyle {
                    index,
                    sub_levels: depths,
                    structure: splits,
                } => {
                    resolved
                        .main_sub_levels
                        .set(index, resolved.sub_levels.len())?;
                    resolved
                        .sub_levels
                        .try_append_one(SubLevels { depths, splits })?;
                }
                _ => {}
            }
        }
        let mut named = false;
        for segment in main {
            let Some((component, value)) = coding_field(siz, segment, payload(segment)?, 0)? else {
                continue;
            };
            let levels = if value > 0x80 {
                named = true;
                resolved.check_downsampling(value & 0x7f, segment)?;
                MainLevels::Downsampled(value & 0x7f)
            } else {
                MainLevels::Dyadic(value)
            };
            match component {
                Some(component) => {
                    resolved.main_components.set(component, levels)?;
                }
                None => resolved.main_default = levels,
            }
        }
        while let Some((sot, after)) = rest.split_first() {
            let end = after
                .iter()
                .position(|segment| segment.marker == Marker::Sot)
                .unwrap_or(after.len());
            let (header, next) = after.split_at(end);
            rest = next;
            if sot.marker != Marker::Sot {
                continue;
            }
            let tile = match payload(sot)? {
                [high, low, ..] => u16::from_be_bytes([*high, *low]),
                _ => return Err(CodestreamError::SizeOverflow),
            };
            let mut defined = HeaderMap::default();
            for segment in header.iter().filter(|segment| segment.marker == ADS) {
                if let Part2SegmentContent::DecompositionStyle {
                    index,
                    sub_levels: depths,
                    structure: splits,
                } = segments::parse(
                    &mut Fields::new(ADS, segment.offset, payload(segment)?),
                    &context,
                )? {
                    defined.set(index, resolved.sub_levels.len())?;
                    resolved
                        .sub_levels
                        .try_append_one(SubLevels { depths, splits })?;
                }
            }
            for segment in header {
                let Some((component, value)) = coding_field(siz, segment, payload(segment)?, 0)?
                else {
                    continue;
                };
                let style = if value > 0x80 {
                    named = true;
                    let index = value & 0x7f;
                    let sub_levels = defined
                        .get(&index)
                        .or(resolved.main_sub_levels.get(&index))
                        .ok_or_else(|| undefined(segment))?;
                    Some(*sub_levels)
                } else {
                    None
                };
                let styles = resolved.tiles.get_or_default(tile)?;
                match component {
                    Some(component) => {
                        styles.components.set(component, style)?;
                    }
                    None => styles.default = Some(style),
                }
            }
        }
        Ok(named.then_some(resolved))
    }

    fn check_downsampling(&self, index: u8, segment: &MarkerSegment) -> Result<()> {
        let splits = self
            .downsamplings
            .get(&index)
            .ok_or_else(|| undefined(segment))?;
        if (1..=MAX_LEVELS).contains(&splits.len()) {
            Ok(())
        } else {
            Err(invalid(
                Some(segment.offset),
                Some(segment.marker),
                "a downsampling style has between one and 32 decomposition levels",
            ))
        }
    }

    fn main_levels(&self, component: Option<u16>) -> Levels<'_> {
        match component
            .and_then(|component| self.main_components.get(&component))
            .unwrap_or(&self.main_default)
        {
            MainLevels::Dyadic(levels) => Levels::Dyadic(*levels),
            MainLevels::Downsampled(index) => Levels::Downsampled(
                self.downsamplings
                    .get(index)
                    .map_or(&[], |splits| splits.as_slice()),
            ),
        }
    }

    /// The structure of `component`, or that of the COD marker segment, by the
    /// main header alone, or `None` when it is that of Part 1.
    fn main_structure(&self, component: Option<u16>) -> Option<Structure<'_>> {
        let levels = self.main_levels(component);
        matches!(levels, Levels::Downsampled(_)).then_some(Structure {
            levels,
            sub_levels: None,
        })
    }

    /// The structure of `component` in `tile`, or `None` when it is that of
    /// Part 1. An ADS marker segment leaves the number of levels, and the
    /// first split of each, to the main header.
    pub(crate) fn structure(&self, tile: u16, component: u16) -> Option<Structure<'_>> {
        self.tile_structure(tile, Some(component))
    }

    fn tile_structure(&self, tile: u16, component: Option<u16>) -> Option<Structure<'_>> {
        let style = self.tiles.get(&tile).and_then(|styles| {
            component
                .and_then(|component| styles.components.get(&component))
                .or(styles.default.as_ref())
        });
        match style {
            Some(None) => None,
            Some(Some(sub_levels)) => Some(Structure {
                levels: self.main_levels(component),
                sub_levels: Some(&self.sub_levels[*sub_levels]),
            }),
            None => self.main_structure(component),
        }
    }
}

fn undefined(segment: &MarkerSegment) -> CodestreamError {
    invalid(
        Some(segment.offset),
        Some(segment.marker),
        "the marker segment refers to an index that no applicable header defines",
    )
}

/// The component of a COD or COC segment, and its field `after` bytes after
/// the decomposition field.
pub(super) fn coding_field(
    siz: &SizMarker,
    segment: &MarkerSegment,
    payload: &[u8],
    after: usize,
) -> Result<Option<(Option<u16>, u8)>> {
    let (component, field) = match segment.marker {
        Marker::Cod => (None, 5),
        Marker::Coc if siz.component_count() < 257 => {
            (payload.first().map(|index| u16::from(*index)), 2)
        }
        Marker::Coc => (
            payload
                .first_chunk()
                .map(|index| u16::from_be_bytes(*index)),
            3,
        ),
        _ => return Ok(None),
    };
    payload
        .get(field + after)
        .map(|value| Some((component, *value)))
        .ok_or_else(|| {
            invalid(
                Some(segment.offset),
                Some(segment.marker),
                "the marker segment is shorter than its fields",
            )
        })
}

/// Counts the sub-bands of tile-components while headers are resolved.
pub(crate) struct Counter<'a> {
    decompositions: Option<&'a Decompositions>,
    remaining: core::cell::Cell<u64>,
}

impl<'a> Counter<'a> {
    pub(crate) fn new(decompositions: Option<&'a Decompositions>) -> Self {
        Self {
            decompositions,
            remaining: core::cell::Cell::new(MAX_COUNTED_SUBBANDS),
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.decompositions.is_some()
    }

    /// The structure of `component`, or that of the COD marker segment alone,
    /// in `tile` or by the main header.
    pub(crate) fn structure(
        &self,
        tile: Option<u16>,
        component: Option<u16>,
    ) -> Option<Structure<'a>> {
        let decompositions = self.decompositions?;
        match tile {
            Some(tile) => decompositions.tile_structure(tile, component),
            None => decompositions.main_structure(component),
        }
    }

    /// Sub-bands of `component`, whose coding style is `style`.
    pub(crate) fn subbands(
        &self,
        tile: Option<u16>,
        component: u16,
        style: CodingStyleMarker,
    ) -> Result<usize> {
        match self.structure(tile, Some(component)) {
            Some(structure) => self.count(structure),
            None => coding_style_subband_count(style),
        }
    }

    /// Sub-bands that the COD marker segment alone gives, whose coding style is
    /// `style`.
    pub(crate) fn default_subbands(
        &self,
        tile: Option<u16>,
        style: CodingStyleMarker,
    ) -> Result<usize> {
        match self.structure(tile, None) {
            Some(structure) => self.count(structure),
            None => coding_style_subband_count(style),
        }
    }

    fn count(&self, structure: Structure<'_>) -> Result<usize> {
        let count = structure.subband_count()?;
        self.charge(count as u64)?;
        Ok(count)
    }

    /// Count `subbands` against the bound.
    pub(crate) fn charge(&self, subbands: u64) -> Result<()> {
        let remaining = self.remaining.get().checked_sub(subbands).ok_or_else(|| {
            unsupported(
                None,
                Some(ADS),
                UnsupportedConstruct::Part2Capabilities,
                "the arbitrary decompositions of a codestream are bounded to 32 Mi sub-bands",
            )
        })?;
        self.remaining.set(remaining);
        Ok(())
    }

    /// What is left of the bound, for [`Self::restore`].
    pub(crate) fn remaining(&self) -> u64 {
        self.remaining.get()
    }

    /// Take back what was counted since `remaining` was left.
    pub(crate) fn restore(&self, remaining: u64) {
        self.remaining.set(remaining);
    }

    /// Check `style`, the coding style that a tile-component with `structure`
    /// takes from its marker segment, and give it the structure's level count.
    /// Until then the count is one less than the number of precinct sizes,
    /// when there are any.
    pub(crate) fn apply(
        &self,
        structure: Option<Structure<'_>>,
        style: &mut CodingStyleMarker,
    ) -> Result<()> {
        let Some(structure) = structure else {
            return Ok(());
        };
        if style.precincts_declared && style.decomposition_levels != structure.level_count() {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the number of precinct sizes is not that of the resolution levels",
            ));
        }
        style.decomposition_levels = structure.level_count();
        structure.check(style)
    }
}

/// The sub-bands of one tile's components, each distinct structure listed
/// once.
pub(crate) struct TileDecompositions<'a> {
    decompositions: Option<&'a Decompositions>,
    tile: u16,
    built: HeaderMap<Structure<'a>, Arc<Decomposition>>,
}

impl<'a> TileDecompositions<'a> {
    pub(crate) fn new(decompositions: Option<&'a Decompositions>, tile: u16) -> Self {
        Self {
            decompositions,
            tile,
            built: HeaderMap::default(),
        }
    }

    /// The sub-bands of `component`, or `None` when they are those of Part 1.
    pub(crate) fn get(&mut self, component: u16) -> Result<Option<Arc<Decomposition>>> {
        let Some(structure) = self
            .decompositions
            .and_then(|decompositions| decompositions.structure(self.tile, component))
        else {
            return Ok(None);
        };
        if let Some(built) = self.built.get(&structure) {
            return Ok(Some(Arc::clone(built)));
        }
        let built = Arc::new(structure.build()?);
        self.built.set(structure, Arc::clone(&built))?;
        Ok(Some(built))
    }

    /// Bytes that the sub-bands listed so far allocate.
    pub(crate) fn bytes(&self) -> u64 {
        self.built.values().map(|built| built.bytes()).sum()
    }
}

#[cfg(test)]
#[path = "decomposition_tests.rs"]
pub(crate) mod tests;
