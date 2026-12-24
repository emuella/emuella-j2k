//! The images of the codec as `emuella-jpip` looks at them.

use crate::{
    catalogue::Target,
    store::{Failure, Store},
};
use emuella_j2k::{DataBin, DataBinTiles, J2kError, TileBins};
use emuella_jpip::{BinKey, Bins, Layout, PrecinctPlace};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    sync::Arc,
    time::Instant,
};

pub(crate) fn bin_key(bin: DataBin) -> Option<BinKey> {
    let (class, id) = match bin {
        DataBin::Precinct(precinct) => (0, precinct),
        DataBin::TileHeader(tile) => (2, tile.into()),
        DataBin::Tile(tile) => (4, tile.into()),
        DataBin::MainHeader => (6, 0),
        DataBin::Metadata(number) => (8, number),
        _ => return None,
    };
    Some(BinKey { class, id })
}

fn data_bin(key: BinKey) -> Option<DataBin> {
    Some(match key.class {
        0 => DataBin::Precinct(key.id),
        2 => DataBin::TileHeader(key.id.try_into().ok()?),
        4 => DataBin::Tile(key.id.try_into().ok()?),
        6 => DataBin::MainHeader,
        8 => DataBin::Metadata(key.id),
        _ => return None,
    })
}

impl Target {
    /// The tile of a precinct (A.3.2).
    pub fn tile_of(&self, precinct: u64) -> u32 {
        // There are at most 65,535 tiles.
        (precinct % self.tile_count.max(1)) as u32
    }

    /// The length of a bin other than a precinct's.
    pub fn length(&self, key: BinKey) -> Option<u64> {
        self.index.length(data_bin(key).filter(|_| key.class != 0)?)
    }
}

fn place(bins: &TileBins, precinct: u64) -> Option<PrecinctPlace> {
    let place = bins.place(precinct)?;
    Some(PrecinctPlace {
        tile: place.tile.into(),
        component: place.component.into(),
        resolution: place.resolution.into(),
        position: place.position.into(),
    })
}

fn precinct(bins: &TileBins, place: PrecinctPlace) -> Option<u64> {
    bins.precinct(emuella_j2k::PrecinctPlace {
        tile: bins.tile(),
        component: place.component.try_into().ok()?,
        resolution: place.resolution.try_into().ok()?,
        position: place.position.try_into().ok()?,
    })
}

fn precincts_across(bins: &TileBins, component: u64, resolution: u64) -> Option<u64> {
    let grid = bins.precinct_grid(component.try_into().ok()?, resolution.try_into().ok()?);
    grid.map(|[across, _]| across.into())
}

/// A target with the packets of one tile, for messages about that tile.
pub(crate) struct View<'a> {
    pub target: &'a Target,
    pub bins: Option<Arc<TileBins>>,
}

impl View<'_> {
    fn of_tile(&self, tile: u64) -> Option<&TileBins> {
        let bins = self.bins.as_deref();
        bins.filter(|bins| u64::from(bins.tile()) == tile)
    }

    fn of_precinct(&self, precinct: u64) -> Option<&TileBins> {
        self.of_tile(self.target.tile_of(precinct).into())
    }

    /// Read a part of a bin that has it.
    pub fn read(&self, key: BinKey, start: u64, bytes: &mut [u8]) -> Result<(), Failure> {
        let found = match data_bin(key).ok_or(Failure::Broken)? {
            DataBin::Precinct(precinct) => {
                let bins = self.of_precinct(precinct).ok_or(Failure::Broken)?;
                self.target
                    .index
                    .read_precinct(bins, precinct, start, bytes)
            }
            bin => self.target.index.read(bin, start, bytes),
        };
        found?.then_some(()).ok_or(Failure::Broken)
    }
}

impl Layout for View<'_> {
    fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        place(self.of_precinct(precinct)?, precinct)
    }
    fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        precinct(self.of_tile(place.tile)?, place)
    }
    fn tiles_across(&self) -> u64 {
        self.target.tiles_across
    }
    fn precincts_across(&self, tile: u64, component: u64, resolution: u64) -> Option<u64> {
        precincts_across(self.of_tile(tile)?, component, resolution)
    }
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        self.of_precinct(precinct)?.layer_end(precinct, layers)
    }
    fn tile_parts(&self, tile: u64) -> Option<u64> {
        self.target.tile_parts(tile)
    }
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        self.target.tile_part(tile, part)
    }
}

impl Bins for View<'_> {
    fn length(&self, key: BinKey) -> Option<u64> {
        match key.class {
            0 => self.layer_end(key.id, u64::MAX),
            _ => self.target.length(key),
        }
    }
    fn boundary(&self, key: BinKey, position: u64) -> u64 {
        let boundary = match data_bin(key) {
            Some(DataBin::Precinct(precinct)) => self.of_precinct(precinct).and_then(|bins| {
                let layers = bins.layers_complete(precinct, position)?;
                bins.layer_end(precinct, layers.into())
            }),
            Some(bin) => self.target.index.boundary(bin, position),
            None => None,
        };
        // A message does not have to end at one.
        boundary.unwrap_or(position)
    }
    fn auxiliary(&self, key: BinKey, end: u64) -> u64 {
        let value = match key.class {
            0 => self
                .of_precinct(key.id)
                .and_then(|bins| bins.layers_complete(key.id, end))
                .map(u64::from),
            _ => self
                .of_tile(key.id)
                .map(|bins| u64::from(bins.levels_missing(end))),
        };
        value.unwrap_or(0)
    }
}

/// A target whose tiles are looked up as they are asked for, for what a request
/// says of its cache. It can name any tile.
pub(crate) struct Survey<'a, 't> {
    pub target: &'a Target,
    pub number: usize,
    pub tiles: &'a DataBinTiles<'t>,
    pub store: &'a Store,
    pub deadline: Instant,
    /// The tile that was asked for last.
    bins: RefCell<Option<(u32, Option<Arc<TileBins>>)>>,
    failure: Cell<Option<Failure>>,
}

impl<'a, 't> Survey<'a, 't> {
    pub fn new(
        (number, target): (usize, &'a Target),
        tiles: &'a DataBinTiles<'t>,
        store: &'a Store,
        deadline: Instant,
    ) -> Self {
        Self {
            target,
            number,
            tiles,
            store,
            deadline,
            bins: RefCell::default(),
            failure: Cell::default(),
        }
    }

    /// The packets of a tile, for one use of them.
    pub fn bins(&self, tile: u32) -> Result<Option<Arc<TileBins>>, Failure> {
        let find = || -> Result<_, J2kError> { self.tiles.bins(tile) };
        self.store.tile(self.number, tile, self.deadline, find)
    }

    /// Let go of the last tile, and tell whether every answer was a true one.
    /// Whoever holds a tile keeps its memory from all others.
    pub fn finish(&self) -> Result<(), Failure> {
        *self.bins.borrow_mut() = None;
        self.failure.get().map_or(Ok(()), Err)
    }

    fn with<T>(&self, tile: u64, get: impl FnOnce(&TileBins) -> Option<T>) -> Option<T> {
        if tile >= self.target.tile_count || self.failure.get().is_some() {
            return None;
        }
        let (tile, mut last) = (tile as u32, self.bins.borrow_mut());
        if last.as_ref().is_none_or(|(number, _)| *number != tile) {
            // One is let go before the next is waited for.
            *last = None;
            match self.bins(tile) {
                Ok(bins) => *last = Some((tile, bins)),
                Err(failure) => self.failure.set(Some(failure)),
            }
        }
        get(last.as_ref()?.1.as_deref()?)
    }
}

impl Layout for Survey<'_, '_> {
    fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        self.with(self.target.tile_of(precinct).into(), |bins| {
            place(bins, precinct)
        })
    }
    fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        self.with(place.tile, |bins| precinct(bins, place))
    }
    fn tiles_across(&self) -> u64 {
        self.target.tiles_across
    }
    fn precincts_across(&self, tile: u64, component: u64, resolution: u64) -> Option<u64> {
        self.with(tile, |bins| precincts_across(bins, component, resolution))
    }
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        self.with(self.target.tile_of(precinct).into(), |bins| {
            bins.layer_end(precinct, layers)
        })
    }
    fn tile_parts(&self, tile: u64) -> Option<u64> {
        self.target.tile_parts(tile)
    }
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        self.target.tile_part(tile, part)
    }
}

/// The answers of a survey to the questions that one request leads to. The
/// model of a session can then take the request in while others wait for it.
pub(crate) struct Answers<'a, 't> {
    survey: &'a Survey<'a, 't>,
    /// While it is not, questions are for the survey.
    done: Cell<bool>,
    precincts: RefCell<BTreeMap<[u64; 4], Option<u64>>>,
    layer_ends: RefCell<BTreeMap<[u64; 2], Option<u64>>>,
}

impl<'a, 't> Answers<'a, 't> {
    /// `ask` asks all the questions.
    pub fn new(survey: &'a Survey<'a, 't>, ask: impl FnOnce(&Self)) -> Result<Self, Failure> {
        let answers = Self {
            survey,
            done: Cell::new(false),
            precincts: RefCell::default(),
            layer_ends: RefCell::default(),
        };
        ask(&answers);
        answers.done.set(true);
        survey.finish().map(|()| answers)
    }
}

impl Layout for Answers<'_, '_> {
    fn place(&self, _: u64) -> Option<PrecinctPlace> {
        // Of use only for statements that a session does not take.
        None
    }
    fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        let key = [
            place.tile,
            place.component,
            place.resolution,
            place.position,
        ];
        if self.done.get() {
            return self.precincts.borrow().get(&key).copied().flatten();
        }
        let precinct = self.survey.precinct(place);
        self.precincts.borrow_mut().insert(key, precinct);
        precinct
    }
    fn tiles_across(&self) -> u64 {
        self.survey.tiles_across()
    }
    fn precincts_across(&self, _: u64, _: u64, _: u64) -> Option<u64> {
        None
    }
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        if self.done.get() {
            let ends = self.layer_ends.borrow();
            // A client that holds nothing is the safe guess.
            return ends.get(&[precinct, layers]).copied().unwrap_or(Some(0));
        }
        let end = self.survey.layer_end(precinct, layers);
        self.layer_ends.borrow_mut().insert([precinct, layers], end);
        end
    }
    fn tile_parts(&self, tile: u64) -> Option<u64> {
        self.survey.tile_parts(tile)
    }
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        self.survey.tile_part(tile, part)
    }
}
