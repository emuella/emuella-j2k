//! A server's model of what its client holds.
use crate::{
    Amount, BinChoice, BinId, BinKey, Error, PlaceIndex, PrecinctPlaces, Query, Statement,
    TilePartStatement,
};
use alloc::{collections::BTreeMap, vec::Vec};

/// One past the last byte of any bin. Holding up to here includes knowing where
/// the bin ends.
const END: u64 = u64::MAX;
/// Separate runs of bytes kept for one bin. More are forgotten, which costs a
/// repeated delivery and nothing else.
const MOST_RUNS: usize = 16;

/// Which precinct a bin holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PrecinctPlace {
    pub tile: u64,
    pub component: u64,
    /// From the lowest, which is 0.
    pub resolution: u64,
    /// In the raster of the precincts of that resolution.
    pub position: u64,
}
/// What a model must know of the target to follow a statement. None says that
/// the target has no such thing, and the statement then changes nothing.
pub trait Layout {
    fn place(&self, precinct: u64) -> Option<PrecinctPlace>;
    fn precinct(&self, place: PrecinctPlace) -> Option<u64>;
    fn tiles_across(&self) -> u64;
    fn precincts_across(&self, tile: u64, component: u64, resolution: u64) -> Option<u64>;
    /// The bytes that the first `layers` packets of a precinct take. With as
    /// many layers as there are, or more, its whole length.
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64>;
    /// The number of tile-parts of a tile, which follow each other in its bin.
    fn tile_parts(&self, tile: u64) -> Option<u64>;
    /// The first byte of a tile-part in the bin of its tile, and one past the
    /// last.
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]>;
}

/// The bytes held of one bin: runs in order, apart from each other.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Held(Vec<(u64, u64)>);
impl Held {
    fn all() -> Self {
        Self(alloc::vec![(0, END)])
    }
    fn add(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let (mut from, mut to) = (start, end);
        let mut runs = self.0.clone();
        runs.retain(|&(a, b)| {
            let apart = b < start || a > end;
            if !apart {
                from = from.min(a);
                to = to.max(b);
            }
            apart
        });
        let at = runs.partition_point(|&(a, _)| a < from);
        runs.insert(at, (from, to));
        // A client may be taken to hold less than it says.
        if runs.len() <= MOST_RUNS {
            self.0 = runs;
        }
    }
    fn remove(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let mut runs = Vec::with_capacity(self.0.len() + 1);
        for &(a, b) in &self.0 {
            if a < start.min(b) {
                runs.push((a, start.min(b)));
            }
            if b > end.max(a) {
                runs.push((end.max(a), b));
            }
        }
        // What was taken away stays away. The last run is the one to forget.
        runs.truncate(MOST_RUNS);
        self.0 = runs;
    }
    /// The first run of bytes from `from` on that is not held, up to `END`.
    fn gap(&self, from: u64) -> Option<(u64, u64)> {
        let mut start = from;
        for &(a, b) in &self.0 {
            if a > start {
                return Some((start, a));
            }
            start = start.max(b);
        }
        (start < END).then_some((start, END))
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    /// Add or take away these bytes.
    Bytes { remove: bool, start: u64, end: u64 },
    /// A statement in layers, whose bytes depend on the precinct.
    Layers { remove: bool, layers: u64 },
    /// These tile-parts, first and last, of whichever tile it is.
    TileParts { remove: bool, parts: [u64; 2] },
}
impl Change {
    fn removes(&self) -> bool {
        match self {
            Self::Bytes { remove, .. }
            | Self::Layers { remove, .. }
            | Self::TileParts { remove, .. } => *remove,
        }
    }
}
#[derive(Clone, Copy, Debug)]
enum Pattern {
    Class(u64),
    Places(PrecinctPlaces),
    Tiles([u64; 2]),
}
/// What a request says of many bins at once, applied to a bin only when that
/// bin comes up.
#[derive(Clone, Debug, Default)]
struct Stated {
    everything: bool,
    patterns: Vec<(usize, Pattern, Change)>,
}
/// What a request says of single bins, with the place of each statement in it.
type Singles = BTreeMap<BinKey, Vec<(usize, Change)>>;

/// Which bytes of which bins a server takes its client to hold.
///
/// Within a session this lasts from request to request, and it is one for all
/// channels to a target. For a request on its own it starts from what the
/// request says and ends with the response.
#[derive(Clone, Debug)]
pub struct ServerModel {
    stated: Stated,
    bins: BTreeMap<BinKey, Held>,
    most_bins: usize,
}
/// The most entries of a request that stand for many bins, such as `P*`.
pub const MOST_PATTERNS: usize = 64;
/// The most entries of a session's model that one request may visit.
const MOST_VISITS: usize = 1 << 20;

impl ServerModel {
    /// A model of a client that holds nothing. It remembers `most_bins` bins,
    /// and data of any others is sent again each time it is asked for.
    pub fn new(most_bins: usize) -> Self {
        Self {
            stated: Stated::default(),
            bins: BTreeMap::new(),
            most_bins,
        }
    }
    /// The model for a request on its own.
    ///
    /// `same_target` says that the request's `tid` is the one that the server
    /// gives this target, or that the request has none. When it is not, what
    /// the request says of its cache is of something else, and is passed over.
    pub fn for_request(
        query: &Query,
        layout: &impl Layout,
        same_target: bool,
        most_bins: usize,
    ) -> Result<Self, Error> {
        let mut model = Self::new(most_bins);
        if !same_target {
            return Ok(model);
        }
        let needs = query.need.is_some() || query.tpneed.is_some();
        model.stated.everything = needs;
        let default = query.default_codestream() == 0;
        let mut singles = Singles::new();
        let mut at = 0;
        for field in [&query.model, &query.need].into_iter().flatten() {
            let mut ours = default;
            for statement in field {
                at += 1;
                match statement {
                    Statement::Codestreams(ranges) => {
                        ours = ranges.iter().any(|range| range.contains(0));
                    }
                    Statement::Bins { .. } if !ours => {}
                    Statement::Bins {
                        remove,
                        bins,
                        amount,
                    } => {
                        let remove = *remove || needs;
                        let change = change(remove, *amount);
                        match target(*bins, layout) {
                            Target::Bin(key) => singles.entry(key).or_default().push((at, change)),
                            Target::Many(pattern) => model.stated.pattern(at, pattern, change)?,
                            Target::None => {}
                        }
                    }
                }
            }
        }
        for field in [&query.tpmodel, &query.tpneed].into_iter().flatten() {
            let mut ours = default;
            for statement in field {
                at += 1;
                match statement {
                    TilePartStatement::Codestreams(ranges) => {
                        ours = ranges.iter().any(|range| range.contains(0));
                    }
                    TilePartStatement::TileParts { .. } if !ours => {}
                    TilePartStatement::TileParts {
                        remove,
                        tiles,
                        parts,
                    } => {
                        let change = Change::TileParts {
                            remove: *remove || needs,
                            parts: *parts,
                        };
                        if tiles[0] == tiles[1] {
                            let key = BinKey::tile(tiles[0]);
                            singles.entry(key).or_default().push((at, change));
                        } else {
                            model.stated.pattern(at, Pattern::Tiles(*tiles), change)?;
                        }
                    }
                }
            }
        }
        // There are no more of these than the request has entries.
        for (key, changes) in singles {
            let held = model.stated.held(key, &changes, layout);
            model.bins.insert(key, held);
        }
        Ok(model)
    }
    /// Apply what a request says of its cache to the model of its session.
    ///
    /// Everything that takes away is honoured, if need be by forgetting all
    /// that the client holds. An addition that would need more room or work
    /// than the model has, or that stands for many bins, is passed over, which
    /// the text allows.
    pub fn update(&mut self, query: &Query, layout: &impl Layout) {
        let mut visits = MOST_VISITS;
        let default = query.default_codestream() == 0;
        let mut ours = default;
        for statement in query.model.iter().flatten() {
            match statement {
                Statement::Codestreams(ranges) => {
                    ours = ranges.iter().any(|range| range.contains(0));
                }
                Statement::Bins { .. } if !ours => {}
                Statement::Bins {
                    remove,
                    bins,
                    amount,
                } => {
                    let change = change(*remove, *amount);
                    match target(*bins, layout) {
                        Target::Bin(key) => self.change(key, change, layout),
                        Target::None => {}
                        Target::Many(pattern) if *remove => {
                            self.each(&mut visits, |key, held| {
                                if matches(pattern, key, true, layout) {
                                    apply(held, key, change, layout);
                                }
                            });
                        }
                        Target::Many(_) => {}
                    }
                }
            }
        }
        ours = default;
        for statement in query.tpmodel.iter().flatten() {
            match statement {
                TilePartStatement::Codestreams(ranges) => {
                    ours = ranges.iter().any(|range| range.contains(0));
                }
                TilePartStatement::TileParts { .. } if !ours => {}
                TilePartStatement::TileParts {
                    remove,
                    tiles,
                    parts,
                } => {
                    let change = Change::TileParts {
                        remove: *remove,
                        parts: *parts,
                    };
                    if *remove {
                        self.each(&mut visits, |key, held| {
                            if matches(Pattern::Tiles(*tiles), key, true, layout) {
                                apply(held, key, change, layout);
                            }
                        });
                        continue;
                    }
                    // Each tile that exists takes a place in the model, so the
                    // model's room bounds the walk.
                    for tile in tiles[0]..=tiles[1] {
                        let key = BinKey::tile(tile);
                        let room = self.bins.len() < self.most_bins || self.bins.contains_key(&key);
                        if !room || visits == 0 || layout.tile_parts(tile).is_none() {
                            break;
                        }
                        visits -= 1;
                        self.change(key, change, layout);
                    }
                }
            }
        }
    }
    fn each(&mut self, visits: &mut usize, mut change: impl FnMut(BinKey, &mut Held)) {
        match visits.checked_sub(self.bins.len()) {
            Some(left) => *visits = left,
            None => self.bins.clear(),
        }
        self.bins.retain(|&key, held| {
            change(key, held);
            !held.0.is_empty()
        });
    }
    fn change(&mut self, key: BinKey, change: Change, layout: &impl Layout) {
        let mut held = self.held(key, layout);
        apply(&mut held, key, change, layout);
        self.keep(key, held);
    }
    fn held(&self, key: BinKey, layout: &impl Layout) -> Held {
        match self.bins.get(&key) {
            Some(held) => held.clone(),
            None => self.stated.held(key, &[], layout),
        }
    }
    fn keep(&mut self, key: BinKey, held: Held) {
        // An empty entry still overrides what the request stated of the bin.
        if held.0.is_empty() && !self.stated.speaks() {
            self.bins.remove(&key);
        } else if self.bins.contains_key(&key) || self.bins.len() < self.most_bins {
            self.bins.insert(key, held);
        }
    }
    /// The number of bins that the model has an entry for.
    pub fn len(&self) -> usize {
        self.bins.len()
    }
    pub fn is_empty(&self) -> bool {
        self.bins.is_empty()
    }
    /// How many bytes from the first the client is taken to hold, and None
    /// when it is taken to hold the whole bin and to know that it does.
    pub fn prefix(&self, key: BinKey, layout: &impl Layout) -> Option<u64> {
        self.gap(key, 0, layout).map(|(start, _)| start)
    }
    /// The first run of bytes from `from` on that the client lacks. An end of
    /// `u64::MAX` is the end of the bin, whatever its length.
    pub fn gap(&self, key: BinKey, from: u64, layout: &impl Layout) -> Option<(u64, u64)> {
        match self.bins.get(&key) {
            Some(held) => held.gap(from),
            None => self.stated.held(key, &[], layout).gap(from),
        }
    }
    /// The client is being sent these bytes. `end` is `u64::MAX` when they are
    /// the last of the bin. False says that the model had no room for it.
    pub fn sent(&mut self, key: BinKey, start: u64, end: u64, layout: &impl Layout) -> bool {
        let mut held = self.held(key, layout);
        held.add(start, end);
        self.keep(key, held);
        self.bins.contains_key(&key)
    }
    /// These bytes were not sent after all.
    pub fn unsent(&mut self, key: BinKey, start: u64, layout: &impl Layout) {
        let mut held = self.held(key, layout);
        held.remove(start, END);
        self.keep(key, held);
    }
}

enum Target {
    Bin(BinKey),
    Many(Pattern),
    None,
}
fn target(bins: BinChoice, layout: &impl Layout) -> Target {
    let (class, id) = match bins {
        BinChoice::MainHeader => return Target::Bin(BinKey { class: 6, id: 0 }),
        BinChoice::Metadata(id) => (8, id),
        BinChoice::Tile(id) => (4, id),
        BinChoice::TileHeader(id) => (2, id),
        BinChoice::Precinct(id) => (0, id),
        BinChoice::Places(PrecinctPlaces {
            tile: Some(PlaceIndex::One(tile)),
            component: Some(PlaceIndex::One(component)),
            resolution: Some(PlaceIndex::One(resolution)),
            position: Some(PlaceIndex::One(position)),
        }) => {
            return match layout.precinct(PrecinctPlace {
                tile,
                component,
                resolution,
                position,
            }) {
                Some(id) => Target::Bin(BinKey { class: 0, id }),
                None => Target::None,
            };
        }
        BinChoice::Places(places) => return Target::Many(Pattern::Places(places)),
    };
    match id {
        BinId::One(id) => Target::Bin(BinKey { class, id }),
        BinId::Every => Target::Many(Pattern::Class(class)),
    }
}
fn change(remove: bool, amount: Amount) -> Change {
    match (amount, remove) {
        (Amount::Whole, _) => Change::Bytes {
            remove,
            start: 0,
            end: END,
        },
        (Amount::Bytes(bytes), false) => Change::Bytes {
            remove,
            start: 0,
            end: bytes,
        },
        (Amount::Bytes(bytes), true) => Change::Bytes {
            remove,
            start: bytes,
            end: END,
        },
        (Amount::Layers(layers), _) => Change::Layers { remove, layers },
    }
}
fn apply(held: &mut Held, key: BinKey, change: Change, layout: &impl Layout) {
    match change {
        Change::Bytes {
            remove: false,
            start,
            end,
        } => held.add(start, end),
        Change::Bytes {
            remove: true,
            start,
            end,
        } => held.remove(start, end),
        Change::Layers { remove, layers } => match (layout.layer_end(key.id, layers), remove) {
            (Some(end), false) => held.add(0, end),
            (Some(end), true) => held.remove(end, END),
            (None, _) => {}
        },
        Change::TileParts { remove, parts } => {
            let Some(last) = layout
                .tile_parts(key.id)
                .and_then(|count| count.checked_sub(1))
            else {
                return;
            };
            let first = layout.tile_part(key.id, parts[0]);
            let end = layout.tile_part(key.id, parts[1].min(last));
            if let (Some([start, _]), Some([_, end])) = (first, end) {
                if !remove {
                    held.add(start, end);
                } else if parts[1] >= last {
                    held.remove(start, END);
                } else {
                    held.remove(start, end);
                }
            }
        }
    }
}
/// `inside` settles a rectangle whose corners are the wrong way round: such a
/// statement adds nothing, and takes away the whole run between them.
fn in_rectangle(index: u64, first: u64, last: u64, across: u64, inside: bool) -> bool {
    if !(first..=last).contains(&index) || across == 0 {
        return false;
    }
    let (left, right) = (first % across, last % across);
    if left > right {
        inside
    } else {
        (left..=right).contains(&(index % across))
    }
}
fn matches(pattern: Pattern, key: BinKey, remove: bool, layout: &impl Layout) -> bool {
    match pattern {
        Pattern::Class(class) => key.class == class,
        Pattern::Tiles([first, last]) => key.class == 4 && (first..=last).contains(&key.id),
        Pattern::Places(places) => {
            if key.class != 0 {
                return false;
            }
            let Some(place) = layout.place(key.id) else {
                return false;
            };
            let run = |index: Option<PlaceIndex>, value: u64| match index {
                None | Some(PlaceIndex::Every) => true,
                Some(PlaceIndex::One(one)) => one == value,
                Some(PlaceIndex::Range(first, last)) => (first..=last).contains(&value),
            };
            let area = |index: Option<PlaceIndex>, value: u64, across: u64| match index {
                Some(PlaceIndex::Range(first, last)) => {
                    in_rectangle(value, first, last, across, remove)
                }
                _ => run(index, value),
            };
            run(places.component, place.component)
                && run(places.resolution, place.resolution)
                && area(places.tile, place.tile, layout.tiles_across())
                && layout
                    .precincts_across(place.tile, place.component, place.resolution)
                    .is_some_and(|across| area(places.position, place.position, across))
        }
    }
}
impl Stated {
    fn speaks(&self) -> bool {
        self.everything || !self.patterns.is_empty()
    }
    fn pattern(&mut self, at: usize, pattern: Pattern, change: Change) -> Result<(), Error> {
        if self.patterns.len() >= MOST_PATTERNS {
            return Err(Error::Limit);
        }
        self.patterns.push((at, pattern, change));
        Ok(())
    }
    /// `single` holds what the request says of this very bin.
    fn held(&self, key: BinKey, single: &[(usize, Change)], layout: &impl Layout) -> Held {
        let mut held = if self.everything {
            Held::all()
        } else {
            Held::default()
        };
        let mut single = single.iter().peekable();
        for &(at, pattern, change) in &self.patterns {
            while let Some((_, change)) = single.next_if(|(own, _)| *own < at) {
                apply(&mut held, key, *change, layout);
            }
            if matches(pattern, key, change.removes(), layout) {
                apply(&mut held, key, change, layout);
            }
        }
        for (_, change) in single {
            apply(&mut held, key, *change, layout);
        }
        held
    }
}
