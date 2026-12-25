//! The JPIP data-bins (ISO/IEC 15444-9:2023 A.3) of a codestream: where each
//! one's bytes are, and which of them a view window needs.
//!
//! The headers and the packet walk are those of the general Part 1 path, so
//! whatever it decodes has data-bins, and whatever it refuses has none. The
//! readings chosen are in `docs/jpip.md`.

mod rebuild;

pub use rebuild::{
    CodestreamRebuild, DataBinForm, HeldDataBin, RebuildError, RebuildLimits, RebuiltCodestream,
    rebuild_codestream,
};

use super::*;
use core::cell::RefCell;
use general_part1::{applies_component_transform, tile_component_styles};

/// One data-bin of a codestream or of the file around it (A.3), numbered as
/// its messages number it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DataBin {
    /// Everything before the first tile-part.
    MainHeader,
    /// The marker segments of every tile-part header of this tile, in order,
    /// without SOT and SOD.
    TileHeader(u32),
    /// Every tile-part of this tile, whole and in order.
    Tile(u32),
    /// Every packet of one precinct, layer by layer. [`TileBins::precinct`]
    /// gives the number.
    Precinct(u64),
    /// Boxes of the file, or the contents of one of them.
    Metadata(u64),
}

/// How much of a [`DataBin`] is wanted, from its first byte on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DataBinAmount {
    /// All of it.
    Whole,
    /// This many bytes.
    Bytes(u64),
    /// The packets of this many quality layers. Of precincts alone.
    Layers(u64),
}

/// One entry of an ordered plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataBinStep {
    /// The data-bin.
    pub bin: DataBin,
    /// How much of it.
    pub amount: DataBinAmount,
}

/// Where a precinct is in its codestream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PrecinctPlace {
    /// The tile.
    pub tile: u32,
    /// The codestream component.
    pub component: u16,
    /// The resolution level, from 0 for the lowest.
    pub resolution: u8,
    /// The place in raster order among the precincts of that resolution.
    pub position: u32,
}

/// What a client wants to see (C.4), in terms of the codestream.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataBinWindow {
    /// How many times the image is halved. A tile-component with fewer
    /// decomposition levels serves with its lowest resolution.
    pub discard_levels: u8,
    /// The first column and row wanted, on the reference grid halved that many
    /// times.
    pub start: [u64; 2],
    /// One past the last column and row wanted.
    pub end: [u64; 2],
    /// The codestream components wanted; `None` is all of them. Those that a
    /// component transform needs beside them are added.
    pub components: Option<Vec<u16>>,
    /// How many quality layers are wanted; `None` is all of them.
    pub layers: Option<u16>,
}

impl DataBinWindow {
    /// Every component and layer from `start` up to `end`, on the reference
    /// grid halved `discard_levels` times.
    #[must_use]
    pub const fn new(discard_levels: u8, start: [u64; 2], end: [u64; 2]) -> Self {
        Self {
            discard_levels,
            start,
            end,
            components: None,
            layers: None,
        }
    }

    /// Returns this window with `components` replaced.
    #[must_use]
    pub fn with_components(mut self, components: Option<Vec<u16>>) -> Self {
        self.components = components;
        self
    }

    /// Returns this window with `layers` replaced.
    #[must_use]
    pub const fn with_layers(mut self, layers: Option<u16>) -> Self {
        self.layers = layers;
        self
    }

    fn is_empty(&self) -> bool {
        self.start[0] >= self.end[0] || self.start[1] >= self.end[1] || self.layers == Some(0)
    }
}

/// The precincts of one resolution of a tile-component.
#[derive(Debug, Clone, Copy)]
struct ResolutionGrid {
    bounds: Part1GridRect,
    exponents: [u8; 2],
    first_cell: [u64; 2],
    across: u32,
    count: u32,
    /// How many precincts the lower resolutions have.
    before: u32,
}

#[derive(Debug, Clone)]
struct ComponentGrid {
    separation: [u64; 2],
    /// How many places away one level of synthesis reaches; `None` where the
    /// sub-bands or the kernel are not those of Part 1.
    reach: Option<u64>,
    resolutions: Vec<ResolutionGrid>,
    /// How many precincts of the tile the components before this one have.
    before: usize,
}

impl ComponentGrid {
    fn levels(&self) -> u8 {
        // A coding style has at most 32 levels.
        (self.resolutions.len() - 1) as u8
    }
}

/// Which components a component transform joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Joined {
    None,
    FirstThree,
    All,
}

/// The precincts of one tile, which its headers alone decide.
#[derive(Debug, Clone)]
struct TileGrid {
    tile: u16,
    tiles: u64,
    layers: u16,
    /// Where the image starts on the reference grid.
    origin: [u64; 2],
    joined: Joined,
    components: Vec<ComponentGrid>,
    precincts: usize,
}

/// The precincts of one resolution that a window needs: a rectangle of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PrecinctRun {
    tile: u16,
    component: u16,
    resolution: u8,
    /// The number of the resolution's first precinct among those of its
    /// tile-component.
    before: u32,
    across: u32,
    columns: [u32; 2],
    rows: [u32; 2],
}

impl PrecinctRun {
    fn positions(self) -> impl Iterator<Item = u32> {
        (self.rows[0]..self.rows[1]).flat_map(move |row| {
            (self.columns[0]..self.columns[1]).map(move |column| row * self.across + column)
        })
    }
}

fn precinct_number(tile: u64, tiles: u64, component: u64, components: u64, sequence: u64) -> u64 {
    // Fewer than 2^22 precincts, 2^14 components and 2^16 tiles.
    tile + (component + sequence * components) * tiles
}

impl TileGrid {
    fn new(scope: &CodestreamPacketScope<'_>, rect: TileRect, tiles: u64) -> Result<Self> {
        let siz = &scope.codestream.siz;
        let state = &scope.effective_headers()?.state;
        let styles = tile_component_styles(state, siz.component_count(), rect.tile_index)?;
        let first = styles.first().ok_or(CodestreamError::SizeOverflow)?;
        let layers = first.layers;
        let mut decompositions =
            TileDecompositions::new(state.decompositions.as_ref(), rect.tile_index);
        let mut components = Vec::new();
        components
            .try_reserve_exact(styles.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        let mut precincts = 0_usize;
        for (index, style) in styles.iter().enumerate() {
            let component = u16::try_from(index).map_err(|_| CodestreamError::SizeOverflow)?;
            let topology = Part1PrecinctTopology::with_decomposition(
                siz,
                rect,
                component,
                *style,
                decompositions.get(component)?,
            )?;
            let separation = siz.components[index];
            let part1 = topology.decomposition.is_none() && state.kernels.is_none();
            let mut within = 0_u32;
            let mut resolutions = Vec::with_capacity(topology.resolutions.len());
            for resolution in &topology.resolutions {
                resolutions.push(ResolutionGrid {
                    bounds: resolution.bounds,
                    exponents: [
                        resolution.precinct_width_exponent,
                        resolution.precinct_height_exponent,
                    ],
                    first_cell: [resolution.first_precinct_x, resolution.first_precinct_y],
                    across: resolution.precinct_cols,
                    count: resolution.precinct_count,
                    before: within,
                });
                within = within
                    .checked_add(resolution.precinct_count)
                    .filter(|count| *count as usize <= MAX_PACKETS_PER_TILE)
                    .ok_or_else(too_many_precincts)?;
            }
            components.push(ComponentGrid {
                separation: [
                    u64::from(separation.horizontal_separation),
                    u64::from(separation.vertical_separation),
                ],
                reach: part1.then_some(match style.transform {
                    WaveletTransform::Reversible53 => 2,
                    WaveletTransform::Irreversible97 => 4,
                }),
                resolutions,
                before: precincts,
            });
            precincts += within as usize;
            if precincts > MAX_PACKETS_PER_TILE {
                return Err(too_many_precincts());
            }
        }
        Ok(Self {
            tile: rect.tile_index,
            tiles,
            layers,
            origin: [siz.image_origin_x, siz.image_origin_y].map(u64::from),
            joined: if applies_component_transform(siz, first) {
                Joined::FirstThree
            } else {
                Joined::None
            },
            components,
            precincts,
        })
    }

    fn resolution(&self, component: u16, resolution: u8) -> Option<&ResolutionGrid> {
        self.components
            .get(usize::from(component))?
            .resolutions
            .get(usize::from(resolution))
    }

    /// Where a precinct is among all of the tile.
    fn slot(&self, component: u16, resolution: u8, position: u32) -> Option<usize> {
        let grid = self.resolution(component, resolution)?;
        (position < grid.count).then(|| {
            self.components[usize::from(component)].before
                + grid.before as usize
                + position as usize
        })
    }

    fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        if precinct % self.tiles != u64::from(self.tile) {
            return None;
        }
        let rest = precinct / self.tiles;
        let components = self.components.len() as u64;
        let component = (rest % components) as u16;
        let sequence = u32::try_from(rest / components).ok()?;
        let resolutions = &self.components[usize::from(component)].resolutions;
        let resolution = resolutions
            .iter()
            .position(|grid| sequence >= grid.before && sequence - grid.before < grid.count)?;
        Some(PrecinctPlace {
            tile: u32::from(self.tile),
            component,
            resolution: resolution as u8,
            position: sequence - resolutions[resolution].before,
        })
    }

    /// Which components `window` takes, themselves or for the component
    /// transform of another.
    fn wanted(&self, window: &DataBinWindow) -> Vec<bool> {
        let Some(components) = &window.components else {
            return alloc::vec![true; self.components.len()];
        };
        let mut wanted = alloc::vec![false; self.components.len()];
        for &component in components {
            if let Some(wanted) = wanted.get_mut(usize::from(component)) {
                *wanted = true;
            }
        }
        let joined = match self.joined {
            Joined::None => 0,
            Joined::FirstThree => 3.min(wanted.len()),
            Joined::All => wanted.len(),
        };
        if wanted[..joined].contains(&true) {
            wanted[..joined].fill(true);
        }
        wanted
    }

    /// The precincts that `window` needs, by component and from the highest
    /// resolution down.
    fn runs(
        &self,
        window: &DataBinWindow,
        mut found: impl FnMut(PrecinctRun) -> Result<()>,
    ) -> Result<()> {
        let wanted = self.wanted(window);
        for (index, component) in self.components.iter().enumerate() {
            let number = index as u16;
            if !wanted[index] {
                continue;
            }
            let kept = component.levels().saturating_sub(window.discard_levels);
            let missing = window.discard_levels.saturating_sub(component.levels());
            let mut needed = component.window(window, self.origin, missing, kept);
            if needed.is_empty() {
                continue;
            }
            for resolution in (0..=kept).rev() {
                let grid = component.resolutions[usize::from(resolution)];
                // Outside Part 1 the whole of each resolution is taken.
                if let (Some(reach), 1..) = (component.reach, resolution) {
                    needed = Part1GridRect {
                        x0: needed.x0.saturating_sub(reach),
                        y0: needed.y0.saturating_sub(reach),
                        x1: needed.x1.saturating_add(reach),
                        y1: needed.y1.saturating_add(reach),
                    };
                } else if component.reach.is_none() {
                    needed = grid.bounds;
                }
                needed = needed.intersection(grid.bounds);
                if needed.is_empty() {
                    break;
                }
                let cells = |from: u64, to: u64, axis: usize| {
                    let cell =
                        |at: u64| ((at >> grid.exponents[axis]) - grid.first_cell[axis]) as u32;
                    [cell(from), cell(to - 1) + 1]
                };
                found(PrecinctRun {
                    tile: self.tile,
                    component: number,
                    resolution,
                    before: grid.before,
                    across: grid.across,
                    columns: cells(needed.x0, needed.x1, 0),
                    rows: cells(needed.y0, needed.y1, 1),
                })?;
                if component.reach.is_some() {
                    // The low-pass half of [a, b) is [ceil(a/2), ceil(b/2)).
                    needed = Part1GridRect {
                        x0: needed.x0.div_ceil(2),
                        y0: needed.y0.div_ceil(2),
                        x1: needed.x1.div_ceil(2),
                        y1: needed.y1.div_ceil(2),
                    };
                }
            }
        }
        Ok(())
    }
}

impl ComponentGrid {
    /// The samples of resolution `kept` that `window` shows, with each edge
    /// between samples moved outwards. `missing` is how many more halvings the
    /// window asks for than the tile-component has.
    ///
    /// The image may start before the component's first sample, which then
    /// shows there too, whichever tile it is in.
    fn window(
        &self,
        window: &DataBinWindow,
        origin: [u64; 2],
        missing: u8,
        kept: u8,
    ) -> Part1GridRect {
        let scale = 1_u64 << missing.min(40);
        let from = |axis: usize| {
            window.start[axis]
                .saturating_mul(scale)
                .saturating_sub(scale - 1)
                / self.separation[axis]
        };
        let halved = 1_u64 << (self.levels() - kept);
        let to = |axis: usize| {
            let end = window.end[axis]
                .saturating_mul(scale)
                .div_ceil(self.separation[axis]);
            let first = origin[axis].div_ceil(self.separation[axis] * halved);
            if window.end[axis] > origin[axis].div_ceil(scale.saturating_mul(halved)) {
                end.max(first + 1)
            } else {
                end
            }
        };
        Part1GridRect {
            x0: from(0),
            y0: from(1),
            x1: to(0),
            y1: to(1),
        }
        .intersection(self.resolutions[usize::from(kept)].bounds)
    }
}

fn too_many_precincts() -> CodestreamError {
    unsupported(
        None,
        Some(Marker::Cod),
        UnsupportedConstruct::PacketDecode,
        "precinct count exceeds the bounded tile parser state",
    )
}

/// One tile-part in the source of the codestream.
#[derive(Debug, Clone, Copy)]
struct TilePartRange {
    start: u64,
    end: u64,
    /// Where it starts in the data-bin of its tile.
    in_tile: u64,
}

/// A packet's first byte in the source, and the end of its bytes in the
/// data-bin of its precinct.
#[derive(Debug, Clone, Copy, Default)]
struct PacketRange {
    start: u64,
    end: u64,
}

/// Every packet of one tile, as the data-bins of its precincts and of the tile
/// divide them.
///
/// It holds 16 bytes for each packet, and none of the codestream. Values are
/// of the index that made them, and mean nothing to another.
#[derive(Debug, Clone)]
pub struct TileBins {
    grid: TileGrid,
    parts: Vec<TilePartRange>,
    /// All layers of a precinct after those of the one before it.
    packets: Vec<PacketRange>,
    /// For each `n`, how much of the tile's data-bin completes the resolutions
    /// up to `n` below the highest of every component that has them.
    complete: Vec<u64>,
}

impl TileBins {
    /// The tile.
    #[must_use]
    pub fn tile(&self) -> u32 {
        u32::from(self.grid.tile)
    }

    /// The number of quality layers.
    #[must_use]
    pub fn layers(&self) -> u16 {
        self.grid.layers
    }

    /// Where the precinct with this data-bin number is; `None` when this tile
    /// has no such precinct.
    #[must_use]
    pub fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        self.grid.place(precinct)
    }

    /// The data-bin number of the precinct at `place` (A.3.2.1), or `None`
    /// when this tile has no such precinct.
    #[must_use]
    pub fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        if place.tile != self.tile() {
            return None;
        }
        let grid = self.grid.resolution(place.component, place.resolution)?;
        (place.position < grid.count).then(|| {
            precinct_number(
                u64::from(self.grid.tile),
                self.grid.tiles,
                u64::from(place.component),
                self.grid.components.len() as u64,
                u64::from(grid.before) + u64::from(place.position),
            )
        })
    }

    /// The columns and rows of precincts that a resolution has. Both are 0
    /// where it is empty.
    #[must_use]
    pub fn precinct_grid(&self, component: u16, resolution: u8) -> Option<[u32; 2]> {
        let grid = self.grid.resolution(component, resolution)?;
        Some([
            grid.across,
            grid.count.checked_div(grid.across).unwrap_or(0),
        ])
    }

    fn layers_of(&self, precinct: u64) -> Option<&[PacketRange]> {
        let place = self.grid.place(precinct)?;
        let slot = self
            .grid
            .slot(place.component, place.resolution, place.position)?;
        let layers = usize::from(self.grid.layers);
        self.packets.get(slot * layers..(slot + 1) * layers)
    }

    /// How many bytes of a precinct's data-bin its first `layers` layers take.
    /// With as many as there are, or more, it is the length of the data-bin.
    #[must_use]
    pub fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        let packets = self.layers_of(precinct)?;
        let layers = usize::try_from(layers)
            .unwrap_or(usize::MAX)
            .min(packets.len());
        Some(match layers.checked_sub(1) {
            Some(last) => packets[last].end,
            None => 0,
        })
    }

    /// How many packets the tile has. The memory that this takes is in
    /// proportion to them.
    #[must_use]
    pub fn packet_count(&self) -> usize {
        self.packets.len()
    }

    /// How many layers the first `bytes` bytes of a precinct's data-bin
    /// complete, which is the auxiliary value of a message that ends there
    /// (A.2.2).
    #[must_use]
    pub fn layers_complete(&self, precinct: u64, bytes: u64) -> Option<u16> {
        let packets = self.layers_of(precinct)?;
        Some(packets.partition_point(|packet| packet.end <= bytes) as u16)
    }

    /// The number of tile-parts.
    #[must_use]
    pub fn tile_parts(&self) -> u32 {
        self.parts.len() as u32
    }

    /// Where a tile-part starts in the data-bin of the tile, and where it
    /// ends.
    #[must_use]
    pub fn tile_part(&self, part: u32) -> Option<[u64; 2]> {
        let range = self.parts.get(usize::try_from(part).ok()?)?;
        Some([range.in_tile, range.in_tile + (range.end - range.start)])
    }

    /// The auxiliary value of a message that ends after the first `bytes`
    /// bytes of the tile's data-bin (A.2.2): the smallest `n` for which every
    /// component has all but its highest `n` resolutions complete. One more
    /// than the most decomposition levels stands for none.
    #[must_use]
    pub fn levels_missing(&self, bytes: u64) -> u8 {
        self.complete
            .iter()
            .position(|end| *end <= bytes)
            .unwrap_or(self.complete.len()) as u8
    }

    /// How much of the tile's data-bin holds every packet that `window` needs,
    /// or 0 when it needs none of the tile.
    #[must_use]
    pub fn window_end(&self, window: &DataBinWindow) -> u64 {
        if window.is_empty() {
            return 0;
        }
        let layers = window
            .layers
            .map_or(self.grid.layers, |layers| layers.min(self.grid.layers));
        let mut end = 0;
        // Nothing in the closure fails.
        let _ = self.grid.runs(window, |run| {
            for position in run.positions() {
                if let Some(slot) = self.grid.slot(run.component, run.resolution, position) {
                    let first = slot * usize::from(self.grid.layers);
                    for layer in 0..usize::from(layers) {
                        end = end.max(self.end_in_tile(first, layer));
                    }
                }
            }
            Ok(())
        });
        end
    }

    /// The end, in the data-bin of the tile, of a layer's packet in the
    /// precinct whose packets start at `first`.
    fn end_in_tile(&self, first: usize, layer: usize) -> u64 {
        let packet = self.packets[first + layer];
        let before = layer
            .checked_sub(1)
            .map_or(0, |layer| self.packets[first + layer].end);
        let after = self
            .parts
            .partition_point(|part| part.start <= packet.start);
        let part = self.parts[after - 1];
        part.in_tile + (packet.start - part.start) + (packet.end - before)
    }

    /// Give `found` each run of source bytes that holds the bytes of a
    /// precinct's data-bin from `start` up to `end`. False when there is no
    /// such precinct or it is shorter.
    fn precinct_ranges(
        &self,
        precinct: u64,
        [start, end]: [u64; 2],
        mut found: impl FnMut(u64, u64) -> Result<()>,
    ) -> Result<bool> {
        let Some(packets) = self.layers_of(precinct) else {
            return Ok(false);
        };
        if start > end || packets.last().is_none_or(|packet| end > packet.end) {
            return Ok(false);
        }
        let first = packets.partition_point(|packet| packet.end <= start);
        let mut before = first.checked_sub(1).map_or(0, |last| packets[last].end);
        for packet in &packets[first..] {
            if before >= end {
                break;
            }
            let (from, to) = (start.max(before), end.min(packet.end));
            if from < to {
                found(packet.start + (from - before), to - from)?;
            }
            before = packet.end;
        }
        Ok(true)
    }
}

/// The data-bins that a view window needs of a codestream, in the order in
/// which they improve the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowPlan {
    tiles: Vec<u32>,
    /// From the lowest resolution up.
    runs: Vec<PrecinctRun>,
    /// Of the tile with the most, and no more than the window wants.
    layers: u16,
    tile_count: u64,
    component_count: u64,
}

impl WindowPlan {
    /// The most rectangles of precincts, one for each resolution of each
    /// tile-component, that a plan may hold.
    pub const MAX_RUNS: usize = 1 << 20;

    /// The tiles that the window needs, in ascending order.
    #[must_use]
    pub fn tiles(&self) -> &[u32] {
        &self.tiles
    }

    /// How many quality layers the plan takes: those of the tile with the most,
    /// or as many as the window wants if that is fewer. 0 without a tile.
    #[must_use]
    pub const fn layers(&self) -> u16 {
        self.layers
    }

    /// How many resolutions of tile-components the plan takes, which
    /// [`Self::MAX_RUNS`] limits. Its memory is in proportion to them.
    #[must_use]
    pub fn run_count(&self) -> usize {
        self.runs.len()
    }

    /// The plan for a JPP-stream: the main header, the header of each tile, and
    /// then each layer in turn of each precinct, from the lowest resolution up.
    /// A precinct comes again for each layer, with a larger amount.
    pub fn precinct_steps(&self) -> impl Iterator<Item = DataBinStep> + '_ {
        let whole = |bin| DataBinStep {
            bin,
            amount: DataBinAmount::Whole,
        };
        core::iter::once(whole(DataBin::MainHeader))
            .chain(
                self.tiles
                    .iter()
                    .map(move |&tile| whole(DataBin::TileHeader(tile))),
            )
            .chain((1..=u64::from(self.layers)).flat_map(move |layers| {
                self.runs.iter().flat_map(move |run| {
                    run.positions().map(move |position| DataBinStep {
                        bin: DataBin::Precinct(precinct_number(
                            u64::from(run.tile),
                            self.tile_count,
                            u64::from(run.component),
                            self.component_count,
                            u64::from(run.before) + u64::from(position),
                        )),
                        amount: DataBinAmount::Layers(layers),
                    })
                })
            }))
    }
}

/// How much of the source a packet walk reads at once.
const WALK_WINDOW_BYTES: usize = 4096;

struct WalkWindow {
    start: usize,
    bytes: Vec<u8>,
    failure: Option<source::SourceError>,
}

/// The joined tile-part payloads of one tile, read a little at a time from
/// their source. A read that fails looks like the end of the payload to the
/// walk, and is kept to be reported in its place.
struct WalkedPayload<'a> {
    source: &'a dyn source::CodestreamSource,
    /// Where each tile-part's payload starts in the joined ones, and where in
    /// the source.
    spans: Vec<(usize, u64)>,
    len: usize,
    window: RefCell<WalkWindow>,
}

impl<'a> WalkedPayload<'a> {
    fn new(source: &'a dyn source::CodestreamSource, spans: &[SourcePayloadSpan]) -> Result<Self> {
        let mut len = 0_usize;
        let mut joined = Vec::with_capacity(spans.len());
        for span in spans {
            joined.push((len, span.source_offset));
            len = len
                .checked_add(span.len)
                .ok_or(CodestreamError::SizeOverflow)?;
        }
        Ok(Self {
            source,
            spans: joined,
            len,
            window: RefCell::new(WalkWindow {
                start: 0,
                bytes: Vec::new(),
                failure: None,
            }),
        })
    }

    /// Where a packet that starts at `offset` in this tile-part starts in the
    /// source.
    fn source_offset(&self, tile_part: usize, offset: usize) -> Option<u64> {
        let (start, source) = self.spans.get(tile_part)?;
        Some(source + offset.checked_sub(*start)? as u64)
    }

    fn span_at(&self, offset: usize) -> Option<usize> {
        (offset < self.len).then(|| {
            self.spans
                .partition_point(|(start, _)| *start <= offset)
                .saturating_sub(1)
        })
    }

    fn fill(&self, window: &mut WalkWindow, offset: usize) -> Option<()> {
        let span = self.span_at(offset)?;
        let (start, source) = self.spans[span];
        let end = self
            .spans
            .get(span + 1)
            .map_or(self.len, |(start, _)| *start);
        window.start = offset;
        window
            .bytes
            .resize((end - offset).min(WALK_WINDOW_BYTES), 0);
        let at = source + (offset - start) as u64;
        if let Err(error) = self.source.read_exact_at(at, &mut window.bytes) {
            window.bytes.clear();
            window.failure.get_or_insert(error);
            return None;
        }
        Some(())
    }
}

impl PacketByteSource for WalkedPayload<'_> {
    fn len(&self) -> usize {
        self.len
    }

    fn byte(&self, offset: usize) -> Option<u8> {
        let mut window = self.window.borrow_mut();
        if !(window.start..window.start + window.bytes.len()).contains(&offset) {
            self.fill(&mut window, offset)?;
        }
        window.bytes.get(offset - window.start).copied()
    }

    /// None is in memory. A walk asks for none.
    fn contiguous_slice(&self, _offset: usize, _len: usize) -> Option<&[u8]> {
        None
    }

    fn append_range(&self, offset: usize, len: usize, output: &mut Vec<u8>) -> Result<()> {
        self.require_range(offset, len)?;
        for at in offset..offset + len {
            output.push(self.byte(at).ok_or(CodestreamError::SizeOverflow)?);
        }
        Ok(())
    }

    fn internal_span_boundary_in(&self, start: usize, end: usize) -> Option<usize> {
        self.spans
            .iter()
            .skip(1)
            .map(|(boundary, _)| *boundary)
            .find(|boundary| start < *boundary && *boundary < end)
    }

    fn packet_tile_part_at(&self, offset: usize) -> Option<usize> {
        self.span_at(offset)
    }
}

/// The tiles of an opened codestream, with its headers resolved once for all
/// of them.
pub struct GeneralPart1Tiles<'a> {
    source: &'a dyn source::CodestreamSource,
    scope: CodestreamPacketScope<'a>,
    spans: &'a HeaderMap<u16, Vec<SourcePayloadSpan>>,
    rects: Vec<TileRect>,
    /// The codestream applies the component transform of ISO/IEC 15444-2.
    array_transform: bool,
}

impl GeneralPart1Tiles<'_> {
    fn grid(&self, rect: TileRect) -> Result<TileGrid> {
        let mut grid = TileGrid::new(&self.scope, rect, self.rects.len() as u64)?;
        if self.array_transform {
            grid.joined = Joined::All;
        }
        Ok(grid)
    }

    /// Find every packet of one tile, by the walk that a decode makes and with
    /// its checks. The source is read a little at a time, and none of it is
    /// kept. `None` when the codestream has no such tile.
    pub fn bins(&self, tile: u32) -> Result<Option<TileBins>> {
        let Some(rect) = self
            .rects
            .iter()
            .find(|rect| u32::from(rect.tile_index) == tile)
        else {
            return Ok(None);
        };
        let spans = self
            .spans
            .get(&rect.tile_index)
            .ok_or(CodestreamError::SizeOverflow)?;
        let grid = self.grid(*rect)?;
        let payload = WalkedPayload::new(self.source, spans)?;
        let mut parts = Vec::with_capacity(spans.len());
        let mut in_tile = 0;
        for span in spans {
            let end = span.source_offset + span.len as u64;
            parts.push(TilePartRange {
                start: span.tile_part_offset,
                end,
                in_tile,
            });
            in_tile += end - span.tile_part_offset;
        }

        // A tile holds a byte of packet header for each packet that it is said
        // to have, so what is kept grows with what was read.
        let mut walked = Vec::<(u32, PacketRange)>::new();
        let result = walk_tile_packets(
            &self.scope,
            *rect,
            &payload,
            None,
            None,
            None,
            PacketOrganisationConfig::GENERAL_PART1,
            HtCodingSetRetention::Complete,
            Some(&mut |packet: WalkedPacket<'_>| {
                let key = packet.key;
                let slot = grid
                    .slot(key.component, key.resolution, key.precinct)
                    .ok_or(CodestreamError::SizeOverflow)?;
                let start = payload
                    .source_offset(packet.tile_part, packet.start)
                    .ok_or(CodestreamError::SizeOverflow)?;
                if walked.len() == walked.capacity() {
                    walked
                        .try_reserve(walked.len().max(64))
                        .map_err(|_| CodestreamError::allocation_failed())?;
                }
                walked.push((
                    // Fewer than 2^22 precincts.
                    slot as u32,
                    PacketRange {
                        start,
                        end: (packet.end - packet.start) as u64,
                    },
                ));
                Ok(())
            }),
        );
        if let Some(failure) = payload.window.into_inner().failure {
            return Err(failure.into());
        }
        result?;

        // The walk has given every packet of every precinct, each precinct's in
        // the order of its layers.
        let layers = usize::from(grid.layers);
        let mut packets = Vec::new();
        packets
            .try_reserve_exact(walked.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        packets.resize(walked.len(), PacketRange::default());
        let mut next = Vec::new();
        next.try_reserve_exact(grid.precincts)
            .map_err(|_| CodestreamError::allocation_failed())?;
        next.resize(grid.precincts, 0_u16);
        for (slot, packet) in walked {
            let slot = slot as usize;
            let layer = usize::from(next[slot]);
            let at = slot * layers + layer;
            let before = match layer {
                0 => 0,
                _ => packets
                    .get(at - 1)
                    .map_or(0, |packet: &PacketRange| packet.end),
            };
            *packets.get_mut(at).ok_or(CodestreamError::SizeOverflow)? = PacketRange {
                start: packet.start,
                end: before + packet.end,
            };
            // At most the 65535 layers that a coding style can have.
            next[slot] = next[slot].saturating_add(1);
        }
        let mut bins = TileBins {
            grid,
            parts,
            packets,
            complete: Vec::new(),
        };
        bins.complete = bins.resolutions_complete();
        Ok(Some(bins))
    }

    /// The data-bins that `window` needs, by the headers alone.
    ///
    /// They hold every code-block that the samples of the window depend on:
    /// each level of synthesis reaches some samples further, and the plan
    /// follows it down. Where a tile-component does not use the sub-bands and
    /// kernels of Part 1, every precinct of the resolutions it needs is taken.
    pub fn plan(&self, window: &DataBinWindow) -> Result<WindowPlan> {
        let siz = &self.scope.codestream.siz;
        let mut plan = WindowPlan {
            tiles: Vec::new(),
            runs: Vec::new(),
            layers: 0,
            tile_count: self.rects.len() as u64,
            component_count: u64::from(siz.component_count()),
        };
        if window.is_empty() {
            return Ok(plan);
        }
        // How far outwards the window's edges can move, on the reference grid.
        let scale = 1_u64 << window.discard_levels.min(40);
        let most = |separation: fn(&ComponentParameters) -> u8| {
            siz.components
                .iter()
                .map(separation)
                .max()
                .map_or(1, u64::from)
        };
        let slack = [
            most(|component| component.horizontal_separation) + 1,
            most(|component| component.vertical_separation) + 1,
        ];
        let near = |axis: usize, from: u64, length: u32| {
            let start = window.start[axis]
                .saturating_sub(slack[axis])
                .saturating_mul(scale);
            let end = window.end[axis]
                .saturating_add(slack[axis])
                .saturating_mul(scale);
            start < from + u64::from(length) && from < end
        };
        for rect in &self.rects {
            let x = u64::from(siz.image_origin_x) + u64::from(rect.x);
            let y = u64::from(siz.image_origin_y) + u64::from(rect.y);
            if !near(0, x, rect.width) || !near(1, y, rect.height) {
                continue;
            }
            let grid = self.grid(*rect)?;
            let before = plan.runs.len();
            grid.runs(window, |run| {
                if plan.runs.len() == WindowPlan::MAX_RUNS {
                    return Err(unsupported(
                        None,
                        None,
                        UnsupportedConstruct::PacketDecode,
                        "the view window needs more tile-component resolutions than one plan holds",
                    ));
                }
                plan.runs.push(run);
                Ok(())
            })?;
            if plan.runs.len() != before {
                plan.tiles.push(u32::from(rect.tile_index));
                plan.layers = plan.layers.max(
                    window
                        .layers
                        .map_or(grid.layers, |layers| layers.min(grid.layers)),
                );
            }
        }
        plan.tiles.sort_unstable();
        plan.runs
            .sort_by_key(|run| (run.resolution, run.tile, run.component));
        Ok(plan)
    }
}

impl TileBins {
    fn resolutions_complete(&self) -> Vec<u64> {
        let layers = usize::from(self.grid.layers);
        let most = self.grid.components.iter().map(ComponentGrid::levels).max();
        // What completes each resolution of each component on its own, as the
        // `n` that it is below the highest.
        let mut complete = alloc::vec![0_u64; usize::from(most.unwrap_or(0)) + 1];
        for component in &self.grid.components {
            let mut so_far = 0_u64;
            for (resolution, grid) in component.resolutions.iter().enumerate() {
                let first = component.before + grid.before as usize;
                for slot in first..first + grid.count as usize {
                    for layer in 0..layers {
                        so_far = so_far.max(self.end_in_tile(slot * layers, layer));
                    }
                }
                let below = usize::from(component.levels()) - resolution;
                complete[below] = complete[below].max(so_far);
            }
        }
        complete
    }
}

impl<S: source::CodestreamSource> GeneralPart1Source<S> {
    /// The tiles of the codestream, with its headers resolved. That costs time
    /// in proportion to the headers, once for the value and not for each tile.
    pub fn tiles(&self) -> Result<GeneralPart1Tiles<'_>> {
        Ok(GeneralPart1Tiles {
            source: self.source(),
            scope: CodestreamPacketScope::new(self.header_bytes(), self.codestream(), None),
            spans: self.payload_spans(),
            rects: tile_regions(self.codestream())?,
            array_transform: self.joins_every_component(),
        })
    }

    fn spans_of(&self, tile: u32) -> Option<&[SourcePayloadSpan]> {
        let tile = u16::try_from(tile).ok()?;
        self.payload_spans().get(&tile).map(Vec::as_slice)
    }

    /// Give `found` each run of the source's bytes that the data-bin holds, in
    /// order: where it starts, and its length. False for a precinct, which
    /// [`TileBins`] finds, for a metadata-bin, and for a tile that the
    /// codestream does not have.
    pub fn bin_ranges(&self, bin: DataBin, mut found: impl FnMut(u64, u64)) -> bool {
        match bin {
            DataBin::MainHeader => {
                // Tile-parts start where the main header ends.
                let end = self
                    .payload_spans()
                    .values()
                    .flatten()
                    .map(|span| span.tile_part_offset)
                    .min();
                found(0, end.unwrap_or(0));
                true
            }
            DataBin::TileHeader(tile) => {
                let sot = sot_payload_len(&self.codestream().siz) as u64 + 4;
                let Some(spans) = self.spans_of(tile) else {
                    return false;
                };
                for span in spans {
                    let start = span.tile_part_offset + sot;
                    found(start, span.source_offset - 2 - start);
                }
                true
            }
            DataBin::Tile(tile) => {
                let Some(spans) = self.spans_of(tile) else {
                    return false;
                };
                for span in spans {
                    let end = span.source_offset + span.len as u64;
                    found(span.tile_part_offset, end - span.tile_part_offset);
                }
                true
            }
            DataBin::Precinct(_) | DataBin::Metadata(_) => false,
        }
    }

    /// Read the bytes of a precinct's data-bin from `offset` on into
    /// `destination`. False, with nothing read, when `tile` has no such
    /// precinct or it ends before that.
    pub fn read_precinct(
        &self,
        tile: &TileBins,
        precinct: u64,
        offset: u64,
        destination: &mut [u8],
    ) -> Result<bool> {
        let Some(end) = offset.checked_add(destination.len() as u64) else {
            return Ok(false);
        };
        let mut filled = 0;
        tile.precinct_ranges(precinct, [offset, end], |start, length| {
            // Runs add up to the length of `destination`.
            let to = filled + length as usize;
            self.source()
                .read_exact_at(start, &mut destination[filled..to])?;
            filled = to;
            Ok(())
        })
    }
}
