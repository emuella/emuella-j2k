//! A small target to serve, laid out by hand.
#![allow(dead_code)]
use emuella_jpip::*;

/// Six tiles, three across. Two components with two resolutions: one precinct
/// in the lower, and two rows of two in the upper. Three layers.
pub struct Toy;
pub const TILES: u64 = 6;
const COMPONENTS: u64 = 2;
const PRECINCTS: u64 = 5;

impl Toy {
    pub fn bytes(key: BinKey) -> Vec<u8> {
        (0..Toy.length(key).unwrap())
            .map(|at| (key.class * 101 + key.id * 31 + at * 7) as u8)
            .collect()
    }
    pub fn precinct_ids() -> std::ops::Range<u64> {
        0..TILES * COMPONENTS * PRECINCTS
    }
}
impl Layout for Toy {
    fn place(&self, precinct: u64) -> Option<PrecinctPlace> {
        let sequence = precinct / (TILES * COMPONENTS);
        (sequence < PRECINCTS).then(|| PrecinctPlace {
            tile: precinct % TILES,
            component: precinct / TILES % COMPONENTS,
            resolution: sequence.min(1),
            position: sequence.saturating_sub(1),
        })
    }
    fn precinct(&self, place: PrecinctPlace) -> Option<u64> {
        let positions = [1, 4].get(usize::try_from(place.resolution).ok()?)?;
        (place.tile < TILES && place.component < COMPONENTS && place.position < *positions).then(
            || {
                let sequence = place.resolution + place.position;
                place.tile + (place.component + sequence * COMPONENTS) * TILES
            },
        )
    }
    fn tiles_across(&self) -> u64 {
        3
    }
    fn precincts_across(&self, _: u64, _: u64, resolution: u64) -> Option<u64> {
        [1, 2].get(resolution as usize).copied()
    }
    /// Seven bytes for each layer, and a few more for the last.
    fn layer_end(&self, precinct: u64, layers: u64) -> Option<u64> {
        self.place(precinct)?;
        Some(if layers >= 3 {
            21 + precinct % 4
        } else {
            layers * 7
        })
    }
    fn tile_parts(&self, tile: u64) -> Option<u64> {
        (tile < TILES).then_some(1 + tile % 3)
    }
    /// Ten bytes for each tile-part.
    fn tile_part(&self, tile: u64, part: u64) -> Option<[u64; 2]> {
        (part < self.tile_parts(tile)?).then_some([part * 10, part * 10 + 10])
    }
}
impl Bins for Toy {
    fn length(&self, key: BinKey) -> Option<u64> {
        match key.class {
            0 => self.layer_end(key.id, 3),
            // The last has no marker segments.
            2 => (TILES - 1)
                .checked_sub(key.id)
                .map(|from_last| from_last * 3),
            4 => Some(self.tile_parts(key.id)? * 10),
            6 => Some(40),
            8 => (key.id < 2).then_some(12),
            _ => None,
        }
    }
    fn boundary(&self, key: BinKey, position: u64) -> u64 {
        let length = self.length(key).unwrap();
        match key.class {
            _ if position >= length => length,
            0 => (position / 7).min(2) * 7,
            4 => position / 10 * 10,
            _ => 0,
        }
    }
    fn auxiliary(&self, key: BinKey, end: u64) -> u64 {
        match key.class {
            0 if end >= self.length(key).unwrap() => 3,
            0 => (end / 7).min(2),
            // Both resolutions are done with the last tile-part, and none is
            // before that.
            _ => u64::from(end < self.length(key).unwrap()) * 2,
        }
    }
}
/// The same numbers every time.
pub struct Numbers(pub u64);
impl Numbers {
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) % limit
    }
}
pub fn query(text: &str) -> Query {
    Query::parse(text, &QueryLimits::default()).unwrap_or_else(|error| panic!("{text}: {error}"))
}
pub fn key(class: u64, id: u64) -> BinKey {
    if class == 4 {
        BinKey::tile(id)
    } else {
        BinKey::new(class, id).unwrap()
    }
}
