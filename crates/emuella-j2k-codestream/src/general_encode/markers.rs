//! Progression order changes, comments, and the marker segments that point to
//! or carry packets: POC, COM, TLM, PLT, PPM, PPT, SOP and EPH (A.6.6 to A.9,
//! PDF pages 54 to 63).

use alloc::vec::Vec;
use core::mem::size_of;
use core::ops::Range;

use super::{
    Execution, GeneralEncodeError, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeOptions,
    GeneralEncodePart2, MAX_COMPONENTS, Result, Store, check_limit, invalid, numbered,
    progression_code, put_u16, put_u32, reserve,
};
use crate::ProgressionOrder;

const POC: u16 = 0xff5f;
const COM: u16 = 0xff64;
const TLM: u16 = 0xff55;
const PLT: u16 = 0xff58;
const PPM: u16 = 0xff60;
const PPT: u16 = 0xff61;

/// The most resolution levels a tile-component has, and so the last end a
/// volume may name (Table A.32, PDF page 55).
const MAX_RESOLUTIONS: u8 = 33;
/// The most bytes in one comment, whose segment length counts four more
/// (Table A.43, PDF page 63).
pub const MAX_COMMENT_BYTES: usize = 65_531;
/// The most marker segments in one series, whose index is a byte.
const MAX_SERIES: u64 = 256;

/// One progression order volume (B.12.2, PDF page 98): the packets of a range
/// of resolution levels and a range of components, in one progression, less
/// those that an earlier volume has already placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeVolume {
    /// First resolution level, 0 to 32.
    pub first_resolution: u8,
    /// End of the resolution levels, exclusive, up to 33. It may lie past the
    /// last level that the image has.
    pub end_resolution: u8,
    /// First component, which the image must have.
    pub first_component: u16,
    /// End of the components, exclusive, up to 16384. It may lie past the
    /// last component, and is then written as the number of components.
    pub end_component: u16,
    /// Packet order within the volume.
    pub progression: ProgressionOrder,
    /// End of the quality layers, exclusive, from 1. The volume places those
    /// that no earlier one has, component and resolution level by resolution
    /// level. The end may lie past the last layer, and is then written as the
    /// number of layers.
    pub end_layer: u16,
}

impl GeneralEncodeVolume {
    /// Describe a volume of every resolution level, component and layer.
    #[must_use]
    pub const fn new(progression: ProgressionOrder) -> Self {
        Self {
            first_resolution: 0,
            end_resolution: MAX_RESOLUTIONS,
            first_component: 0,
            end_component: MAX_COMPONENTS as u16,
            progression,
            end_layer: u16::MAX,
        }
    }

    /// Returns this volume limited to resolution levels `first` to before
    /// `end`.
    #[must_use]
    pub const fn with_resolutions(mut self, first: u8, end: u8) -> Self {
        self.first_resolution = first;
        self.end_resolution = end;
        self
    }

    /// Returns this volume limited to components `first` to before `end`.
    #[must_use]
    pub const fn with_components(mut self, first: u16, end: u16) -> Self {
        self.first_component = first;
        self.end_component = end;
        self
    }

    /// Returns this volume limited to quality layers before `end`.
    #[must_use]
    pub const fn with_end_layer(mut self, end: u16) -> Self {
        self.end_layer = end;
        self
    }

    /// Whether the volume has a component's packets of one resolution level,
    /// in any layer.
    fn covers(&self, component: u16, resolution: u8) -> bool {
        (self.first_resolution..self.end_resolution).contains(&resolution)
            && (self.first_component..self.end_component).contains(&component)
    }
}

/// The progression order volumes of one tile, in place of the image's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeTileProgression<'a> {
    /// Tile index, in raster order from zero.
    pub tile: u16,
    /// The volumes, in codestream order: one or more.
    pub volumes: &'a [GeneralEncodeVolume],
}

impl<'a> GeneralEncodeTileProgression<'a> {
    /// Describe the progression order volumes of `tile`.
    #[must_use]
    pub const fn new(tile: u16, volumes: &'a [GeneralEncodeVolume]) -> Self {
        Self { tile, volumes }
    }
}

/// One comment, of 1 to [`MAX_COMMENT_BYTES`] bytes (A.9.2, PDF page 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeComment<'a> {
    /// Binary data.
    Binary(&'a [u8]),
    /// ISO/IEC 8859-15 text. The bytes are written as they are, so text with
    /// characters outside ASCII must already be in that encoding.
    Latin(&'a [u8]),
}

/// Where the packet headers go. All of an image's go to one place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodePacketHeaders {
    /// In the bit stream, each before its packet's data.
    #[default]
    BitStream,
    /// Together in the main header, in PPM marker segments (A.7.4, PDF page
    /// 59). They hold under 16 MiB.
    MainHeader,
    /// In the header of the tile-part that holds the packets, in PPT marker
    /// segments (A.7.5, PDF page 60). They hold under 16 MiB a tile-part.
    TilePartHeaders,
}

/// The optional markers of a codestream, the progression order changes and
/// Part 2 extensions that take a marker segment to describe, and the quality
/// layers. The default writes none of the markers, uses no extension, and has
/// one layer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeMarkers<'a> {
    /// Progression order volumes for every tile, in codestream order, or none
    /// to keep the progression of the options throughout. Together the
    /// volumes must cover every packet. A POC marker segment in the main
    /// header describes them, and overrides the progression of the options.
    pub progression_volumes: &'a [GeneralEncodeVolume],
    /// Tiles with progression order volumes of their own, in ascending tile
    /// order. A POC marker segment in the tile's first tile-part header
    /// describes them.
    pub tile_progressions: &'a [GeneralEncodeTileProgression<'a>],
    /// Start each packet's data in the bit stream with an SOP marker segment.
    pub start_of_packet: bool,
    /// End each packet header, wherever it goes, with an EPH marker.
    pub end_of_packet_header: bool,
    /// List every tile-part's length in the main header, in TLM marker
    /// segments.
    pub tile_part_lengths: bool,
    /// List every packet's length in its tile-part's header, in PLT marker
    /// segments. The lengths are of what the bit stream holds: any SOP marker
    /// segment and the packet's data, with the packet header if it is there.
    pub packet_lengths: bool,
    /// Where the packet headers go.
    pub packet_headers: GeneralEncodePacketHeaders,
    /// Comments for the main header, in order.
    pub comments: &'a [GeneralEncodeComment<'a>],
    /// The quality layers, of components with any block coder.
    pub quality_layers: GeneralEncodeLayers<'a>,
    /// The extensions of ISO/IEC 15444-2 to use.
    pub part2: GeneralEncodePart2<'a>,
}

impl<'a> GeneralEncodeMarkers<'a> {
    /// Returns these markers with `progression_volumes` replaced.
    #[must_use]
    pub const fn with_progression_volumes(mut self, volumes: &'a [GeneralEncodeVolume]) -> Self {
        self.progression_volumes = volumes;
        self
    }

    /// Returns these markers with `tile_progressions` replaced.
    #[must_use]
    pub const fn with_tile_progressions(
        mut self,
        progressions: &'a [GeneralEncodeTileProgression<'a>],
    ) -> Self {
        self.tile_progressions = progressions;
        self
    }

    /// Returns these markers with `start_of_packet` replaced.
    #[must_use]
    pub const fn with_start_of_packet(mut self, start_of_packet: bool) -> Self {
        self.start_of_packet = start_of_packet;
        self
    }

    /// Returns these markers with `end_of_packet_header` replaced.
    #[must_use]
    pub const fn with_end_of_packet_header(mut self, end_of_packet_header: bool) -> Self {
        self.end_of_packet_header = end_of_packet_header;
        self
    }

    /// Returns these markers with `tile_part_lengths` replaced.
    #[must_use]
    pub const fn with_tile_part_lengths(mut self, tile_part_lengths: bool) -> Self {
        self.tile_part_lengths = tile_part_lengths;
        self
    }

    /// Returns these markers with `packet_lengths` replaced.
    #[must_use]
    pub const fn with_packet_lengths(mut self, packet_lengths: bool) -> Self {
        self.packet_lengths = packet_lengths;
        self
    }

    /// Returns these markers with `packet_headers` replaced.
    #[must_use]
    pub const fn with_packet_headers(mut self, packet_headers: GeneralEncodePacketHeaders) -> Self {
        self.packet_headers = packet_headers;
        self
    }

    /// Returns these markers with `comments` replaced.
    #[must_use]
    pub const fn with_comments(mut self, comments: &'a [GeneralEncodeComment<'a>]) -> Self {
        self.comments = comments;
        self
    }

    /// Returns these markers with `quality_layers` replaced.
    #[must_use]
    pub const fn with_quality_layers(mut self, quality_layers: GeneralEncodeLayers<'a>) -> Self {
        self.quality_layers = quality_layers;
        self
    }

    /// Returns these markers with `part2` replaced.
    #[must_use]
    pub const fn with_part2(mut self, part2: GeneralEncodePart2<'a>) -> Self {
        self.part2 = part2;
        self
    }

    /// The volumes that the tile has for itself. The tiles must have passed
    /// [`check`](Self::check).
    pub(super) fn tile_volumes(&self, tile: u16) -> Option<&'a [GeneralEncodeVolume]> {
        self.tile_progressions
            .binary_search_by_key(&tile, |progression| progression.tile)
            .ok()
            .map(|place| self.tile_progressions[place].volumes)
    }

    /// Every progression that the marker segments name.
    pub(super) fn progressions(&self) -> impl Iterator<Item = ProgressionOrder> {
        self.tile_progressions
            .iter()
            .map(|tile| tile.volumes)
            .chain([self.progression_volumes])
            .flatten()
            .map(|volume| volume.progression)
    }

    /// Check everything but whether the volumes cover the packets.
    pub(super) fn check(&self, components: usize, tiles: u64) -> Result<()> {
        check_volumes(self.progression_volumes, components)?;
        for progression in self.tile_progressions {
            if progression.volumes.is_empty() {
                return Err(invalid(
                    "tile_progressions",
                    "a tile's own progression needs a volume",
                ));
            }
            check_volumes(progression.volumes, components)?;
        }
        if !self
            .tile_progressions
            .is_sorted_by(|last, next| last.tile < next.tile)
        {
            return Err(invalid(
                "tile_progressions",
                "tiles must be in ascending order, each once",
            ));
        }
        if self
            .tile_progressions
            .last()
            .is_some_and(|last| u64::from(last.tile) >= tiles)
        {
            return Err(invalid("tile_progressions", "the image has no such tile"));
        }
        if self.comments.iter().any(|comment| {
            let (_, bytes) = comment.parts();
            !(1..=MAX_COMMENT_BYTES).contains(&bytes.len())
        }) {
            return Err(invalid("comments", "a comment has 1 to 65531 bytes"));
        }
        Ok(())
    }
}

/// The ranges of Table A.32 (PDF page 55), and the most volumes whose POC
/// marker segment has a length.
fn check_volumes(volumes: &[GeneralEncodeVolume], components: usize) -> Result<()> {
    check_limit(
        "progression order volumes in a header",
        volumes.len() as u64,
        (u16::MAX as usize - 2).div_euclid(volume_bytes(components)) as u64,
    )?;
    for volume in volumes {
        if volume.first_resolution >= volume.end_resolution
            || volume.end_resolution > MAX_RESOLUTIONS
        {
            return Err(invalid(
                "volume",
                "resolution levels must run from 0 to at most 33, and not be empty",
            ));
        }
        if volume.first_component >= volume.end_component
            || usize::from(volume.end_component) > MAX_COMPONENTS
            || usize::from(volume.first_component) >= components
        {
            return Err(invalid(
                "volume",
                "components must start with one of the image's, end by 16384, and not be empty",
            ));
        }
        if volume.end_layer == 0 {
            return Err(invalid("volume", "layers must not be empty"));
        }
    }
    Ok(())
}

/// The bytes that describe one volume (equation A-6, PDF page 55).
fn volume_bytes(components: usize) -> usize {
    if components < 257 { 7 } else { 9 }
}

impl<'a> GeneralEncodeComment<'a> {
    /// The registration value of Table A.44 (PDF page 63), and the bytes.
    fn parts(&self) -> (u16, &'a [u8]) {
        match self {
            Self::Binary(bytes) => (0, bytes),
            Self::Latin(bytes) => (1, bytes),
        }
    }
}

/// Which volume places the packets of each component, resolution level and
/// quality layer: the first to cover them.
#[derive(Debug, Clone)]
pub(super) struct Schedule<'a> {
    volumes: &'a [GeneralEncodeVolume],
    components: usize,
    /// How many layers there are.
    layers: u16,
    /// The number of the volume that places the first layer, by resolution
    /// level, then component.
    first: Vec<u16>,
}

/// Quality layers of a component's packets of one resolution level that one
/// volume places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Placed {
    pub(super) layers: Range<u16>,
    pub(super) volume: u16,
}

const NO_VOLUME: u16 = u16::MAX;

/// The schedule of each tile: its own, or else the image's, if any.
pub(super) struct Schedules<'a> {
    markers: &'a GeneralEncodeMarkers<'a>,
    components: usize,
    resolutions: usize,
    layers: u16,
    image: Option<Schedule<'a>>,
    tile: Option<Schedule<'a>>,
    execution: &'a Execution<'a>,
}

/// The most resolution levels that a tile-component of the image has.
fn resolutions(image: &GeneralEncodeImage<'_>, options: &GeneralEncodeOptions) -> usize {
    numbered(image)
        .map(|(_, component)| usize::from(component.coding(options).decomposition_levels) + 1)
        .fold(0, usize::max)
}

/// The most bytes that a [`Schedules`] holds while it makes one.
pub(super) fn schedule_bytes(
    markers: &GeneralEncodeMarkers<'_>,
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
) -> u64 {
    let components = image.components.len();
    let table = components * resolutions(image, options) * size_of::<u16>();
    let schedule = |volumes: &[GeneralEncodeVolume]| match volumes.len() {
        0 => 0,
        // The volume numbers, and how to pass over the components that have
        // one.
        _ => table + (components + 1) * size_of::<usize>(),
    };
    let tiles = markers.tile_progressions.iter();
    // A tile's schedule is made while the last one is held.
    (schedule(markers.progression_volumes)
        + 2 * tiles.map(|tile| schedule(tile.volumes)).fold(0, usize::max)) as u64
}

impl<'a> Schedules<'a> {
    pub(super) fn new(
        markers: &'a GeneralEncodeMarkers<'a>,
        image: &GeneralEncodeImage<'_>,
        options: &GeneralEncodeOptions,
        layers: u16,
        execution: &'a Execution<'a>,
    ) -> Result<Self> {
        let volumes = markers.progression_volumes;
        let components = image.components.len();
        let resolutions = resolutions(image, options);
        Ok(Self {
            markers,
            components,
            resolutions,
            layers,
            image: (!volumes.is_empty())
                .then(|| Schedule::new(volumes, components, resolutions, layers, execution))
                .transpose()?,
            tile: None,
            execution,
        })
    }

    pub(super) fn execution(&self) -> &'a Execution<'a> {
        self.execution
    }

    /// The schedule of a tile, unless its packets keep the progression of the
    /// options.
    pub(super) fn tile(&mut self, tile: u16) -> Result<Option<&Schedule<'a>>> {
        self.tile = self
            .markers
            .tile_volumes(tile)
            .map(|volumes| {
                Schedule::new(
                    volumes,
                    self.components,
                    self.resolutions,
                    self.layers,
                    self.execution,
                )
            })
            .transpose()?;
        Ok(self.tile.as_ref().or(self.image.as_ref()))
    }
}

impl<'a> Schedule<'a> {
    /// The schedule of checked volumes, over `resolutions` resolution levels.
    pub(super) fn new(
        volumes: &'a [GeneralEncodeVolume],
        components: usize,
        resolutions: usize,
        layers: u16,
        execution: &Execution<'_>,
    ) -> Result<Self> {
        let mut schedule = Self {
            volumes,
            components,
            layers,
            first: Vec::new(),
        };
        reserve(&mut schedule.first, components * resolutions)?;
        schedule.first.resize(components * resolutions, NO_VOLUME);
        // `next[c]` leads to the first component from `c` on that no volume
        // has yet, so that volumes that overlap cost nothing where they do.
        let mut next = Vec::new();
        reserve(&mut next, components + 1)?;
        for (resolution, row) in schedule.first.chunks_mut(components).enumerate() {
            next.clear();
            next.extend(0..=components);
            for (volume, number) in volumes.iter().zip(0_u16..) {
                execution.check()?;
                let levels = volume.first_resolution.into()..volume.end_resolution.into();
                if !levels.contains(&resolution) {
                    continue;
                }
                let end = components.min(volume.end_component.into());
                let mut component = first_free(&mut next, volume.first_component.into());
                while component < end {
                    row[component] = number;
                    next[component] = component + 1;
                    component = first_free(&mut next, component + 1);
                }
            }
        }
        Ok(schedule)
    }

    pub(super) fn progression(&self, volume: u16) -> ProgressionOrder {
        self.volumes[usize::from(volume)].progression
    }

    /// The layers of a component's packets of one resolution level, by the
    /// volume that places them, in codestream order. They are all of the
    /// layers unless the volumes leave some out.
    ///
    /// B.12.2 (PDF page 98): a volume starts where the ones before it ended,
    /// so it places what lies between the farthest end among those and its
    /// own.
    pub(super) fn placed(
        &self,
        component: u16,
        resolution: u8,
    ) -> impl Iterator<Item = Placed> + use<'a> {
        let place = usize::from(resolution) * self.components + usize::from(component);
        let first = self.first.get(place).map_or(NO_VOLUME, |first| *first);
        let (volumes, layers) = (self.volumes, self.layers);
        let mut end = 0;
        // Volumes past the one that ends with the last layer are not visited,
        // which for one layer is the first. Every other one that is visited
        // is weighed against the two packets or more of these layers.
        let mut rest = (first..NO_VOLUME).zip(volumes.iter().skip(first.into()));
        core::iter::from_fn(move || {
            while end < layers {
                let (number, volume) = rest.next()?;
                if volume.covers(component, resolution) && volume.end_layer > end {
                    let start = core::mem::replace(&mut end, volume.end_layer.min(layers));
                    return Some(Placed {
                        layers: start..end,
                        volume: number,
                    });
                }
            }
            None
        })
    }
}

/// Follow `next` to a component that leads to itself, halving the path.
fn first_free(next: &mut [usize], mut component: usize) -> usize {
    while next[component] != component {
        next[component] = next[next[component]];
        component = next[component];
    }
    component
}

/// Write a POC marker segment (A.6.6) of checked volumes, unless there are
/// none.
pub(super) fn put_progression_changes(
    output: &mut Store<'_, u8>,
    volumes: &[GeneralEncodeVolume],
    components: usize,
    layers: u16,
) -> Result<()> {
    if volumes.is_empty() {
        return Ok(());
    }
    let length = 2 + volumes.len() * volume_bytes(components);
    output.room(2 + length)?;
    put_u16(output, POC);
    put_u16(output, segment_length(length)?);
    let put_component = |output: &mut Vec<u8>, component: u16| {
        if components < 257 {
            // The one end that does not fit, 256, is written as 0.
            output.push(component as u8);
        } else {
            put_u16(output, component);
        }
    };
    for volume in volumes {
        output.push(volume.first_resolution);
        put_component(output, volume.first_component);
        // Nor does one past the last layer.
        put_u16(output, volume.end_layer.min(layers));
        output.push(volume.end_resolution);
        // An end past the last component says no more than the number of them.
        put_component(output, volume.end_component.min(components as u16));
        output.push(progression_code(volume.progression));
    }
    Ok(())
}

/// The bytes of a COM marker segment (A.9.2) besides its text: the marker,
/// the length and the registration value.
const COMMENT_FRAME: usize = 6;

/// The bytes of the marker segments of all comments.
pub(super) fn comment_bytes(comments: &[GeneralEncodeComment<'_>]) -> u64 {
    comments
        .iter()
        .map(|comment| (COMMENT_FRAME + comment.parts().1.len()) as u64)
        .fold(0, u64::saturating_add)
}

/// Write a COM marker segment (A.9.2) for each checked comment.
pub(super) fn put_comments(
    output: &mut Store<'_, u8>,
    comments: &[GeneralEncodeComment<'_>],
) -> Result<()> {
    for comment in comments {
        let (registration, bytes) = comment.parts();
        output.room(COMMENT_FRAME + bytes.len())?;
        put_u16(output, COM);
        put_u16(output, segment_length(4 + bytes.len())?);
        put_u16(output, registration);
        output.extend_from_slice(bytes);
    }
    Ok(())
}

/// The bytes of all POC marker segments in tile-part headers.
pub(super) fn tile_progression_bytes(
    markers: &GeneralEncodeMarkers<'_>,
    components: usize,
) -> usize {
    let tiles = markers.tile_progressions.iter();
    tiles
        .map(|tile| 4 + tile.volumes.len() * volume_bytes(components))
        .sum()
}

fn segment_length(length: usize) -> Result<u16> {
    u16::try_from(length).map_err(|_| GeneralEncodeError::SizeOverflow)
}

/// Items that a series of marker segments carries, none of them divided
/// between two segments.
pub(super) struct Series<'e> {
    pub(super) bytes: Store<'e, u8>,
    /// Where each item ends in `bytes`.
    ends: Store<'e, usize>,
    execution: &'e Execution<'e>,
}

impl<'e> Series<'e> {
    pub(super) fn new(execution: &'e Execution<'e>) -> Self {
        Self {
            bytes: Store::new(execution),
            ends: Store::new(execution),
            execution,
        }
    }

    /// How many bytes and items there are.
    pub(super) fn filled(&self) -> (usize, usize) {
        (self.bytes.len(), self.ends.len())
    }

    /// Append the items of `other` between two fillings of it.
    pub(super) fn append(
        &mut self,
        other: &Series<'_>,
        start: (usize, usize),
        end: (usize, usize),
    ) -> Result<()> {
        let own = self.bytes.len();
        self.bytes.append(&other.bytes[start.0..end.0])?;
        self.ends.room(end.1 - start.1)?;
        let ends = &other.ends[start.1..end.1];
        self.ends.extend(ends.iter().map(|end| end - start.0 + own));
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
    }

    /// An item by number, or nothing past the last.
    pub(super) fn item(&self, number: usize) -> &[u8] {
        let start = number
            .checked_sub(1)
            .map_or(Some(0), |last| self.ends.get(last).copied());
        start
            .zip(self.ends.get(number).copied())
            .map_or(&[], |(start, end)| &self.bytes[start..end])
    }

    /// Append an item.
    fn push(&mut self, item: &[u8]) -> Result<()> {
        self.bytes.append(item)?;
        self.end_item()
    }

    /// Make an item of the bytes since the last one.
    pub(super) fn end_item(&mut self) -> Result<()> {
        self.ends.append(&[self.bytes.len()])
    }

    /// Append the packet headers of one tile-part to a PPM series. A segment
    /// must end with a whole packet header, so Nppm goes with the first
    /// (A.7.4, PDF page 59).
    pub(super) fn push_tile_part(&mut self, headers: &Series<'_>) -> Result<()> {
        let length =
            u32::try_from(headers.bytes.len()).map_err(|_| GeneralEncodeError::SizeOverflow)?;
        let start = self.bytes.len() + 4;
        self.bytes.room(4 + headers.bytes.len())?;
        put_u32(&mut self.bytes, length);
        if headers.ends.is_empty() {
            return self.end_item();
        }
        self.bytes.extend_from_slice(&headers.bytes);
        self.ends.room(headers.ends.len())?;
        self.ends.extend(headers.ends.iter().map(|end| start + end));
        Ok(())
    }

    /// Append a packet length: seven bits a byte from the most significant,
    /// with the top bit set in all bytes but the last (Table A.36, PDF page
    /// 58).
    pub(super) fn push_packet_length(&mut self, length: usize) -> Result<()> {
        let mut bytes = [0; usize::BITS.div_ceil(7) as usize];
        let mut first = bytes.len() - 1;
        let mut rest = length;
        bytes[first] = (rest & 0x7f) as u8;
        while rest > 0x7f {
            rest >>= 7;
            first -= 1;
            bytes[first] = 0x80 | (rest & 0x7f) as u8;
        }
        self.push(&bytes[first..])
    }

    /// Write the items as numbered segments of `marker`, as few as hold them
    /// in order. Every segment repeats `style` after its number.
    fn put(
        &self,
        output: &mut Store<'_, u8>,
        (marker, resource): (u16, &'static str),
        style: &[u8],
    ) -> Result<()> {
        let overhead = 3 + style.len();
        let bounds = segment_bounds(&self.ends, usize::from(u16::MAX) - overhead, self.execution)?;
        check_limit(resource, bounds.len() as u64, MAX_SERIES)?;
        output.room(self.bytes.len() + (2 + overhead) * bounds.len())?;
        let mut start = 0;
        for (&end, index) in bounds.iter().zip(0_u8..=u8::MAX) {
            put_u16(output, marker);
            put_u16(output, segment_length(overhead + end - start)?);
            output.push(index);
            output.extend_from_slice(style);
            output.extend_from_slice(&self.bytes[start..end]);
            start = end;
        }
        Ok(())
    }

    /// Write packet lengths as PLT marker segments (A.7.3).
    pub(super) fn put_packet_lengths(&self, output: &mut Store<'_, u8>) -> Result<()> {
        self.put(output, (PLT, "PLT marker segments in a tile-part"), &[])
    }

    /// Write packet headers as PPT marker segments (A.7.5).
    pub(super) fn put_tile_part_packet_headers(&self, output: &mut Store<'_, u8>) -> Result<()> {
        self.put(output, (PPT, "PPT marker segments in a tile-part"), &[])
    }

    /// Write packet headers as PPM marker segments (A.7.4).
    pub(super) fn put_main_packet_headers(&self, output: &mut Store<'_, u8>) -> Result<()> {
        self.put(output, (PPM, "PPM marker segments"), &[])
    }
}

/// Where each segment ends when as many of the items ending at `ends` as fit
/// `capacity` bytes go in each.
fn segment_bounds<'e>(
    ends: &[usize],
    capacity: usize,
    execution: &'e Execution<'e>,
) -> Result<Store<'e, usize>> {
    let mut bounds = Store::new(execution);
    let (mut start, mut last) = (0, 0);
    for &end in ends {
        if end - start > capacity {
            bounds.append(&[last])?;
            start = last;
            check_limit(
                "bytes for one packet header in a marker segment",
                (end - start) as u64,
                capacity as u64,
            )?;
        }
        last = end;
    }
    if last > start {
        bounds.append(&[last])?;
    }
    Ok(bounds)
}

/// Write the tile index and length of every tile-part, in codestream order,
/// as TLM marker segments (A.7.1) in the smallest fields that hold them.
pub(super) fn put_tile_part_lengths(
    output: &mut Store<'_, u8>,
    tile_parts: &[(u16, u32)],
) -> Result<()> {
    let tiles = tile_parts.last().map_or(0, |last| usize::from(last.0) + 1);
    // Tiles are in index order here, so one tile-part each needs no index.
    // An index of 255 is left to the wider field (Table A.33, PDF page 57).
    let index_bytes = match tiles {
        _ if tiles == tile_parts.len() => 0,
        ..=255 => 1,
        _ => 2,
    };
    let wide = tile_parts
        .iter()
        .any(|(_, length)| *length > u16::MAX.into());
    let length_bytes = if wide { 4 } else { 2 };
    let mut series = Series::new(output.execution());
    for (tile, length) in tile_parts {
        let (tile, length) = (tile.to_be_bytes(), length.to_be_bytes());
        series.bytes.room(6)?;
        series
            .bytes
            .extend_from_slice(&tile[tile.len() - index_bytes..]);
        series
            .bytes
            .extend_from_slice(&length[length.len() - length_bytes..]);
        series.end_item()?;
    }
    // Table A.34 (PDF page 57).
    let style = (index_bytes as u8) << 4 | u8::from(wide) << 6;
    series.put(output, (TLM, "TLM marker segments"), &[style])
}

#[cfg(test)]
mod tests;
