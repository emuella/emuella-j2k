//! What a client says of its cache: the `model`, `tpmodel`, `need` and
//! `tpneed` fields.
use crate::{
    BinKey, CacheModel, Known,
    query::Refusal,
    syntax::{IndexRange, join, list, uint},
};
use alloc::vec::Vec;
use core::fmt;

/// One entry of a `model` or `need` field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Statement {
    /// The entries that follow are of these codestreams.
    Codestreams(Vec<IndexRange>),
    Bins {
        /// The client does not hold this. Never set in a `need` field.
        remove: bool,
        bins: BinChoice,
        amount: Amount,
    },
}
/// The data-bins that a statement is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinChoice {
    MainHeader,
    Metadata(BinId),
    Tile(BinId),
    TileHeader(BinId),
    Precinct(BinId),
    /// Precincts by their place in the image.
    Places(PrecinctPlaces),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinId {
    One(u64),
    /// Every bin of the class that matters to the window.
    Every,
}
/// Precincts by tile, component, resolution level from the lowest, and
/// position in the resolution's raster. None is any value.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PrecinctPlaces {
    pub tile: Option<PlaceIndex>,
    pub component: Option<PlaceIndex>,
    pub resolution: Option<PlaceIndex>,
    pub position: Option<PlaceIndex>,
}
/// For tiles and positions a range gives the top left and bottom right corners
/// of a rectangle, and for components and resolutions a run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaceIndex {
    One(u64),
    Range(u64, u64),
    Every,
}
/// How much of a bin a statement is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Amount {
    Whole,
    /// Its first bytes. A statement that removes keeps these and no more.
    Bytes(u64),
    /// The packets of a precinct's first layers, likewise.
    Layers(u64),
}
/// One entry of a `tpmodel` or `tpneed` field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TilePartStatement {
    Codestreams(Vec<IndexRange>),
    TileParts {
        /// The client does not hold these. Never set in a `tpneed` field.
        remove: bool,
        /// First and last tile, both included.
        tiles: [u64; 2],
        /// First and last tile-part of each of those tiles, both included.
        parts: [u64; 2],
    },
}

impl BinChoice {
    fn many(&self) -> bool {
        match self {
            Self::MainHeader => false,
            Self::Metadata(id) | Self::Tile(id) | Self::TileHeader(id) | Self::Precinct(id) => {
                *id == BinId::Every
            }
            Self::Places(places) => {
                let many = |index: Option<PlaceIndex>| {
                    index.is_some_and(|index| !matches!(index, PlaceIndex::One(_)))
                };
                many(places.tile)
                    || many(places.component)
                    || many(places.resolution)
                    || many(places.position)
            }
        }
    }
}
impl Statement {
    /// Whether only a request without a session may carry this.
    pub(crate) fn needs_no_session(&self) -> bool {
        match self {
            Self::Codestreams(ranges) => !matches!(ranges.as_slice(), [one] if one.is_one()),
            Self::Bins { bins, .. } => bins.many(),
        }
    }
}

/// `most` limits the entries, and the codestream ranges with them.
pub(crate) fn parse_statements(
    text: &str,
    most: usize,
    may_remove: bool,
) -> Result<Vec<Statement>, Refusal> {
    let mut out: Vec<Statement> = Vec::new();
    entries(text, most, |entry| {
        out.push(match entry {
            Entry::Codestreams(ranges) => Statement::Codestreams(ranges),
            Entry::Element(text) => {
                let (remove, text) = removal(text, may_remove)?;
                let (name, amount) = match text.split_once(':') {
                    None => (text, Amount::Whole),
                    Some((name, amount)) => match amount.strip_prefix('L') {
                        Some(layers) => (name, Amount::Layers(uint(layers)?)),
                        None => (name, Amount::Bytes(uint(amount)?)),
                    },
                };
                let bins = parse_bins(name)?;
                let fits = match amount {
                    Amount::Whole => true,
                    Amount::Bytes(_) => !matches!(bins, BinChoice::Places(_)),
                    Amount::Layers(_) => {
                        matches!(bins, BinChoice::Places(_) | BinChoice::Precinct(_))
                    }
                };
                if !fits {
                    return Err(Refusal::Malformed);
                }
                Statement::Bins {
                    remove,
                    bins,
                    amount,
                }
            }
        });
        Ok(())
    })?;
    Ok(out)
}
pub(crate) fn parse_tile_parts(
    text: &str,
    most: usize,
    may_remove: bool,
) -> Result<Vec<TilePartStatement>, Refusal> {
    let mut out = Vec::new();
    entries(text, most, |entry| {
        out.push(match entry {
            Entry::Codestreams(ranges) => TilePartStatement::Codestreams(ranges),
            Entry::Element(text) => {
                let (remove, text) = removal(text, may_remove)?;
                let number = |text: &str| -> Result<[u64; 2], Refusal> {
                    let (tile, part) = text.split_once('.').ok_or(Refusal::Malformed)?;
                    Ok([uint(tile)?, uint(part)?])
                };
                let (first, last) = match text.split_once('-') {
                    Some((first, last)) => (number(first)?, number(last)?),
                    None => (number(text)?, number(text)?),
                };
                if last[0] < first[0] || last[1] < first[1] {
                    return Err(Refusal::Malformed);
                }
                TilePartStatement::TileParts {
                    remove,
                    tiles: [first[0], last[0]],
                    parts: [first[1], last[1]],
                }
            }
        });
        Ok(())
    })?;
    Ok(out)
}
enum Entry<'a> {
    Codestreams(Vec<IndexRange>),
    Element(&'a str),
}
/// Every qualifier must have an element after it.
fn entries(
    text: &str,
    most: usize,
    mut take: impl FnMut(Entry<'_>) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let mut left = most;
    let mut open = false;
    for part in text.split(',') {
        left = left.checked_sub(1).ok_or(Refusal::Limit)?;
        if let Some(ranges) = part.strip_prefix('[') {
            let ranges = ranges.strip_suffix(']').ok_or(Refusal::Malformed)?;
            if open {
                return Err(Refusal::Malformed);
            }
            let ranges = list(ranges, ';', left, IndexRange::parse)?;
            left -= ranges.len();
            open = true;
            take(Entry::Codestreams(ranges))?;
        } else {
            open = false;
            take(Entry::Element(part))?;
        }
    }
    if open {
        return Err(Refusal::Malformed);
    }
    Ok(())
}
fn removal(text: &str, allowed: bool) -> Result<(bool, &str), Refusal> {
    match text.strip_prefix('-') {
        Some(_) if !allowed => Err(Refusal::Malformed),
        Some(rest) => Ok((true, rest)),
        None => Ok((false, text)),
    }
}
fn parse_bins(name: &str) -> Result<BinChoice, Refusal> {
    let bin = |id: &str| match id {
        "*" => Ok(BinId::Every),
        _ => Ok(BinId::One(uint(id)?)),
    };
    if name == "Hm" {
        Ok(BinChoice::MainHeader)
    } else if let Some(id) = name.strip_prefix('H') {
        Ok(BinChoice::TileHeader(bin(id)?))
    } else if let Some(id) = name.strip_prefix('M') {
        Ok(BinChoice::Metadata(bin(id)?))
    } else if let Some(id) = name.strip_prefix('T') {
        Ok(BinChoice::Tile(bin(id)?))
    } else if let Some(id) = name.strip_prefix('P') {
        Ok(BinChoice::Precinct(bin(id)?))
    } else {
        parse_places(name).map(BinChoice::Places)
    }
}
fn parse_places(text: &str) -> Result<PrecinctPlaces, Refusal> {
    let mut out = PrecinctPlaces::default();
    let mut rest = text;
    while let Some(kind) = rest.chars().next() {
        let slot = match kind {
            't' => &mut out.tile,
            'c' => &mut out.component,
            'r' => &mut out.resolution,
            'p' => &mut out.position,
            _ => return Err(Refusal::Malformed),
        };
        let end = rest[1..]
            .find(|c: char| c.is_ascii_alphabetic())
            .map_or(rest.len(), |at| at + 1);
        let index = match rest[1..end].split_once('-') {
            Some((first, last)) => {
                let (first, last) = (uint(first)?, uint(last)?);
                if last < first {
                    return Err(Refusal::Malformed);
                }
                PlaceIndex::Range(first, last)
            }
            None if &rest[1..end] == "*" => PlaceIndex::Every,
            None => PlaceIndex::One(uint(&rest[1..end])?),
        };
        if slot.replace(index).is_some() {
            return Err(Refusal::Malformed);
        }
        rest = &rest[end..];
    }
    if out == PrecinctPlaces::default() {
        return Err(Refusal::Malformed);
    }
    Ok(out)
}

fn write_codestreams(f: &mut fmt::Formatter<'_>, ranges: &[IndexRange]) -> fmt::Result {
    write!(f, "[{}]", join(ranges, ';'))
}
impl fmt::Display for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codestreams(ranges) => write_codestreams(f, ranges),
            Self::Bins {
                remove,
                bins,
                amount,
            } => {
                if *remove {
                    write!(f, "-")?;
                }
                match bins {
                    BinChoice::MainHeader => write!(f, "Hm")?,
                    BinChoice::Metadata(id) => write!(f, "M{id}")?,
                    BinChoice::Tile(id) => write!(f, "T{id}")?,
                    BinChoice::TileHeader(id) => write!(f, "H{id}")?,
                    BinChoice::Precinct(id) => write!(f, "P{id}")?,
                    BinChoice::Places(places) => {
                        for (name, index) in [
                            ('t', places.tile),
                            ('c', places.component),
                            ('r', places.resolution),
                            ('p', places.position),
                        ] {
                            match index {
                                Some(PlaceIndex::One(index)) => write!(f, "{name}{index}")?,
                                Some(PlaceIndex::Range(first, last)) => {
                                    write!(f, "{name}{first}-{last}")?;
                                }
                                Some(PlaceIndex::Every) => write!(f, "{name}*")?,
                                None => {}
                            }
                        }
                    }
                }
                match amount {
                    Amount::Whole => Ok(()),
                    Amount::Bytes(bytes) => write!(f, ":{bytes}"),
                    Amount::Layers(layers) => write!(f, ":L{layers}"),
                }
            }
        }
    }
}
impl fmt::Display for BinId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::One(id) => write!(f, "{id}"),
            Self::Every => write!(f, "*"),
        }
    }
}
impl fmt::Display for TilePartStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codestreams(ranges) => write_codestreams(f, ranges),
            Self::TileParts {
                remove,
                tiles,
                parts,
            } => {
                if *remove {
                    write!(f, "-")?;
                }
                write!(f, "{}.{}", tiles[0], parts[0])?;
                if tiles[0] != tiles[1] || parts[0] != parts[1] {
                    write!(f, "-{}.{}", tiles[1], parts[1])?;
                }
                Ok(())
            }
        }
    }
}

fn statement(key: BinKey, known: Option<Known>, remove: bool) -> Option<Statement> {
    let id = BinId::One(key.id);
    Some(Statement::Bins {
        remove,
        bins: match key.class {
            0 => BinChoice::Precinct(id),
            2 => BinChoice::TileHeader(id),
            4 => BinChoice::Tile(id),
            6 => BinChoice::MainHeader,
            8 => BinChoice::Metadata(id),
            _ => return None,
        },
        amount: match known {
            Some(Known::Prefix(bytes)) => Amount::Bytes(bytes),
            Some(Known::Complete) | None => Amount::Whole,
        },
    })
}
impl Statement {
    /// The statements that say what `held` holds, for a request without a session.
    pub fn declare(held: &CacheModel) -> Vec<Self> {
        held.iter()
            .filter_map(|(&key, &known)| statement(key, Some(known), false))
            .collect()
    }
    /// The statements that take a server from what it believes to what is held.
    ///
    /// `believed` is what the client last told the server, with all that the
    /// server has sent on the session since. A bin that has gone, or has shrunk,
    /// is removed, and one that has grown is added.
    pub fn correct(believed: &CacheModel, held: &CacheModel) -> Vec<Self> {
        let reach = |known: Option<&Known>| match known {
            None => 0,
            Some(Known::Prefix(bytes)) => *bytes,
            Some(Known::Complete) => u64::MAX,
        };
        let mut out = Vec::new();
        for (&key, known) in believed {
            let now = held.get(&key);
            if reach(now) < reach(Some(known)) {
                out.extend(statement(key, now.copied(), true));
            }
        }
        for (&key, known) in held {
            if reach(Some(known)) > reach(believed.get(&key)) {
                out.extend(statement(key, Some(*known), false));
            }
        }
        out
    }
}
