//! Tile, tile-component, resolution, sub-band, precinct and code-block
//! geometry of ISO/IEC 15444-1:2024 Annex B, on absolute coordinates.
//!
//! Every rectangle is half open. Coordinates are `u64`, so a division by
//! `2^32` (32 decomposition levels) and the products of B.12.1 need no
//! special case.

/// A half-open rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rect {
    pub(super) x0: u64,
    pub(super) y0: u64,
    pub(super) x1: u64,
    pub(super) y1: u64,
}

impl Rect {
    pub(super) fn width(self) -> u64 {
        self.x1.saturating_sub(self.x0)
    }

    pub(super) fn height(self) -> u64 {
        self.y1.saturating_sub(self.y0)
    }

    pub(super) fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    /// The samples of a component of these separations that the rectangle
    /// holds on the reference grid (equations B-2 and B-12, PDF pages 80 and
    /// 82).
    pub(super) fn sampled(self, (x, y): (u8, u8)) -> Self {
        Self {
            x0: self.x0.div_ceil(x.into()),
            y0: self.y0.div_ceil(y.into()),
            x1: self.x1.div_ceil(x.into()),
            y1: self.y1.div_ceil(y.into()),
        }
    }

    /// Each coordinate divided by `2^shift`, rounded up (equation B-14, PDF
    /// page 85).
    pub(super) fn reduced(self, shift: u8) -> Self {
        Self {
            x0: ceil_shift(self.x0, shift),
            y0: ceil_shift(self.y0, shift),
            x1: ceil_shift(self.x1, shift),
            y1: ceil_shift(self.y1, shift),
        }
    }

    fn intersection(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    /// The cells of a grid of pitch `2^x` by `2^y`, anchored at zero, that
    /// this rectangle touches. An empty rectangle touches none.
    fn cells(self, (x, y): (u8, u8)) -> Self {
        if self.is_empty() {
            return Self {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            };
        }
        Self {
            x0: self.x0 >> x,
            y0: self.y0 >> y,
            x1: ceil_shift(self.x1, x),
            y1: ceil_shift(self.y1, y),
        }
    }
}

fn ceil_shift(value: u64, shift: u8) -> u64 {
    let floor = value >> shift;
    floor + u64::from(floor << shift != value)
}

/// The image area and the tiles that divide it (B.2 and B.3, PDF pages 80 to
/// 82). The first tile holds the image's first sample: equations B-3 and B-4
/// are checked before one is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TileGrid {
    pub(super) image: Rect,
    pub(super) tile_size: (u64, u64),
    pub(super) tile_origin: (u64, u64),
}

impl TileGrid {
    /// Tiles across and down (equation B-5).
    fn extent(&self) -> (u64, u64) {
        (
            (self.image.x1 - self.tile_origin.0).div_ceil(self.tile_size.0),
            (self.image.y1 - self.tile_origin.1).div_ceil(self.tile_size.1),
        )
    }

    pub(super) fn count(&self) -> u64 {
        let (across, down) = self.extent();
        across * down
    }

    /// Every tile's part of the image, in raster order, which is that of the
    /// tile indices (equations B-6 to B-11).
    pub(super) fn tiles(self) -> impl Iterator<Item = Rect> {
        let (across, down) = self.extent();
        let start = move |column, row| {
            (
                self.tile_origin.0 + column * self.tile_size.0,
                self.tile_origin.1 + row * self.tile_size.1,
            )
        };
        (0..down).flat_map(move |row| {
            (0..across).map(move |column| {
                let ((x0, y0), (x1, y1)) = (start(column, row), start(column + 1, row + 1));
                Rect { x0, y0, x1, y1 }.intersection(self.image)
            })
        })
    }
}

/// The orientation of a sub-band, horizontal filter first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Orientation {
    Ll,
    Hl,
    Lh,
    Hh,
}

impl Orientation {
    /// Whether the band holds the horizontal, and the vertical, high-pass
    /// samples: the offsets of Table B.1 (PDF page 86).
    pub(super) fn high(self) -> (bool, bool) {
        match self {
            Self::Ll => (false, false),
            Self::Hl => (true, false),
            Self::Lh => (false, true),
            Self::Hh => (true, true),
        }
    }

    /// The base-2 logarithm of the sub-band gain, Table E.1 (PDF page 129).
    pub(super) fn log2_gain(self) -> u8 {
        let (x, y) = self.high();
        u8::from(x) + u8::from(y)
    }
}

/// One sub-band of a tile-component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Band {
    pub(super) orientation: Orientation,
    /// The band's rectangle in its own coordinates.
    pub(super) rect: Rect,
    /// Where the band starts in a plane holding the in-place transform.
    pub(super) plane_origin: (u64, u64),
}

/// The coding geometry of one tile-component.
#[derive(Debug, Clone, Copy)]
pub(super) struct TileComponent {
    pub(super) rect: Rect,
    pub(super) levels: u8,
    /// Code-block exponents `xcb` and `ycb`.
    pub(super) code_block: (u8, u8),
    /// Precinct exponents by resolution level.
    pub(super) precincts: PrecinctExponents,
}

/// Precinct exponents `PPx` and `PPy` for each resolution level, from the
/// lowest.
pub(super) type PrecinctExponents = [(u8, u8); 33];

impl TileComponent {
    /// Precinct exponents `PPx` and `PPy` of a resolution level.
    fn precinct_exponents(&self, resolution: u8) -> (u8, u8) {
        self.precincts[usize::from(resolution)]
    }

    /// Precinct exponents in a resolution level's sub-bands, where a precinct
    /// is half as wide and high above level zero (B.7, PDF page 87). Only
    /// level zero may have an exponent of zero (Table A.21, PDF page 49).
    fn band_precinct_exponents(&self, resolution: u8) -> (u8, u8) {
        let (x, y) = self.precinct_exponents(resolution);
        let halved = u8::from(resolution > 0);
        (x - halved, y - halved)
    }

    /// The code-block exponents in force at a resolution level (equations
    /// B-17 and B-18, PDF page 87).
    fn code_block_exponents(&self, resolution: u8) -> (u8, u8) {
        let (x, y) = self.band_precinct_exponents(resolution);
        (self.code_block.0.min(x), self.code_block.1.min(y))
    }

    /// The rectangle of resolution level `resolution` (equation B-14).
    pub(super) fn resolution(&self, resolution: u8) -> Rect {
        self.rect.reduced(self.levels - resolution)
    }

    /// The sub-bands that resolution level `resolution` adds, in packet
    /// order: LL, or HL, LH and HH (B.9 and B.10).
    pub(super) fn bands(&self, resolution: u8) -> impl Iterator<Item = Band> + use<> {
        let orientations: &'static [Orientation] = if resolution == 0 {
            &[Orientation::Ll]
        } else {
            &[Orientation::Hl, Orientation::Lh, Orientation::Hh]
        };
        let level = self.levels - resolution + u8::from(resolution > 0);
        let rect = self.rect;
        // The in-place transform packs the low-pass samples first.
        let low = rect.reduced(level);
        orientations.iter().map(move |&orientation| {
            let (high_x, high_y) = orientation.high();
            Band {
                orientation,
                rect: band_rect(rect, level, orientation),
                plane_origin: (
                    if high_x { low.width() } else { 0 },
                    if high_y { low.height() } else { 0 },
                ),
            }
        })
    }

    /// The precinct cells of a resolution level (equation B-16, PDF page 86).
    pub(super) fn precincts(&self, resolution: u8) -> Rect {
        self.resolution(resolution)
            .cells(self.precinct_exponents(resolution))
    }

    /// The code-block cells of one precinct in one sub-band. A precinct
    /// without coefficients in the band has none.
    pub(super) fn code_blocks(
        &self,
        resolution: u8,
        (precinct_x, precinct_y): (u64, u64),
        band: &Band,
    ) -> CodeBlocks {
        let (px, py) = self.band_precinct_exponents(resolution);
        let area = band.rect.intersection(Rect {
            x0: precinct_x << px,
            y0: precinct_y << py,
            x1: (precinct_x + 1) << px,
            y1: (precinct_y + 1) << py,
        });
        let exponents = self.code_block_exponents(resolution);
        CodeBlocks {
            area,
            cells: area.cells(exponents),
            exponents,
        }
    }

    /// The code-blocks of one sub-band in every precinct together. A
    /// code-block is never larger than a precinct, so no precinct edge splits
    /// one and the band's own cells are all of them.
    pub(super) fn band_code_blocks(&self, resolution: u8, band: &Band) -> u64 {
        let cells = band.rect.cells(self.code_block_exponents(resolution));
        cells.width().saturating_mul(cells.height())
    }

    /// The reference-grid position at which the position progressions of
    /// B.12.1.3 to B.12.1.5 (PDF pages 97 and 98) reach a precinct, for a
    /// tile starting at `tile_origin`: the precinct's own corner, or the
    /// tile's when the precinct starts before it.
    pub(super) fn precinct_position(
        &self,
        resolution: u8,
        (precinct_x, precinct_y): (u64, u64),
        (separation_x, separation_y): (u8, u8),
        (tile_x, tile_y): (u64, u64),
    ) -> (u64, u64) {
        let (ppx, ppy) = self.precinct_exponents(resolution);
        let reduction = self.levels - resolution;
        // A cell index is at most the component's extent shifted back down,
        // so neither shift nor product exceeds 2^41.
        let corner = |cell: u64, exponent: u8, separation: u8| {
            (cell << (exponent + reduction)) * u64::from(separation)
        };
        (
            corner(precinct_x, ppx, separation_x).max(tile_x),
            corner(precinct_y, ppy, separation_y).max(tile_y),
        )
    }
}

/// The code-blocks of one precinct in one sub-band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CodeBlocks {
    area: Rect,
    /// The touched code-block cells.
    pub(super) cells: Rect,
    exponents: (u8, u8),
}

impl CodeBlocks {
    /// The code-block rectangles in raster order, in band coordinates.
    pub(super) fn iter(self) -> impl Iterator<Item = Rect> {
        let (x, y) = self.exponents;
        (self.cells.y0..self.cells.y1).flat_map(move |row| {
            (self.cells.x0..self.cells.x1).map(move |column| {
                self.area.intersection(Rect {
                    x0: column << x,
                    y0: row << y,
                    x1: (column + 1) << x,
                    y1: (row + 1) << y,
                })
            })
        })
    }
}

/// A sub-band's rectangle at decomposition level `level` (equation B-15, PDF
/// page 85).
fn band_rect(rect: Rect, level: u8, orientation: Orientation) -> Rect {
    if level == 0 {
        return rect;
    }
    let (high_x, high_y) = orientation.high();
    let offset = |high: bool| if high { 1_u64 << (level - 1) } else { 0 };
    // The offset is below one sample of the band, so a coordinate it would
    // carry below zero rounds up to zero, which is what saturation gives.
    Rect {
        x0: rect.x0.saturating_sub(offset(high_x)),
        y0: rect.y0.saturating_sub(offset(high_y)),
        x1: rect.x1.saturating_sub(offset(high_x)),
        y1: rect.y1.saturating_sub(offset(high_y)),
    }
    .reduced(level)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn rect(x0: u64, y0: u64, x1: u64, y1: u64) -> Rect {
        Rect { x0, y0, x1, y1 }
    }

    fn component(rect: Rect, levels: u8, code_block: (u8, u8)) -> TileComponent {
        TileComponent {
            rect,
            levels,
            code_block,
            precincts: [(15, 15); 33],
        }
    }

    /// The worked example of B.4 (PDF pages 83 and 84): two components of
    /// separations 1 and 2 on a grid of 1432 by 954, cut by an image origin
    /// of (152, 234) and tiles of 396 by 297.
    #[test]
    fn tiles_follow_the_example_of_b_4() {
        let grid = TileGrid {
            image: rect(152, 234, 1432, 954),
            tile_size: (396, 297),
            tile_origin: (0, 0),
        };
        assert_eq!(grid.image.sampled((1, 1)), rect(152, 234, 1432, 954));
        assert_eq!(grid.image.sampled((2, 2)), rect(76, 117, 716, 477));
        let columns = [(152, 396), (396, 792), (792, 1188), (1188, 1432)];
        let rows = [(234, 297), (297, 594), (594, 891), (891, 954)];
        let tiles: Vec<_> = grid.tiles().collect();
        assert_eq!((grid.count(), tiles.len()), (16, 16));
        for (index, tile) in tiles.iter().enumerate() {
            let ((x0, x1), (y0, y1)) = (columns[index % 4], rows[index / 4]);
            assert_eq!(*tile, rect(x0, y0, x1, y1));
        }
        // Interior tiles of the second component differ in height.
        let size = |tile: Rect| (tile.width(), tile.height());
        assert_eq!(size(tiles[5].sampled((2, 2))), (198, 148));
        assert_eq!(size(tiles[9].sampled((2, 2))), (198, 149));
    }

    /// Columns 5 to 11 of a component at one level, with precincts of two
    /// samples at the lowest resolution and four above. The lowest holds
    /// samples 3 to 5, in cells 1 and 2 of width two; the full one is cut at
    /// 8. The high band holds samples 2 to 5, for columns 5, 7, 9 and 11,
    /// whose precincts of two cut code-blocks of four.
    #[test]
    fn declared_precincts_divide_resolutions_and_code_blocks() {
        let mut component = component(rect(5, 0, 12, 1), 1, (2, 2));
        component.precincts[0] = (1, 1);
        component.precincts[1] = (2, 2);
        assert_eq!(component.resolution(0), rect(3, 0, 6, 1));
        assert_eq!(component.precincts(0), rect(1, 0, 3, 1));
        assert_eq!(component.precincts(1), rect(1, 0, 3, 1));
        let blocks = |resolution, cell| -> Vec<_> {
            let band = component.bands(resolution).next().unwrap();
            component
                .code_blocks(resolution, (cell, 0), &band)
                .iter()
                .collect()
        };
        assert_eq!(blocks(0, 1), [rect(3, 0, 4, 1)]);
        assert_eq!(blocks(0, 2), [rect(4, 0, 6, 1)]);
        assert_eq!(blocks(1, 1), [rect(2, 0, 4, 1)]);
        assert_eq!(blocks(1, 2), [rect(4, 0, 6, 1)]);
        let high = component.bands(1).next().unwrap();
        assert_eq!(component.band_code_blocks(1, &high), 2);
        // The precincts that start before the tile are met at its own corner.
        let position = |resolution, cell| {
            component
                .precinct_position(resolution, (cell, 0), (1, 1), (5, 0))
                .0
        };
        assert_eq!((position(0, 1), position(0, 2)), (5, 8));
        assert_eq!((position(1, 1), position(1, 2)), (5, 8));
    }

    /// Bands of a 13 by 6 component at two levels, by counting samples: the
    /// first split leaves columns 0, 2, .., 12 low and 1, 3, .., 11 high,
    /// the second splits the seven low columns into four and three.
    #[test]
    fn bands_partition_a_component() {
        let component = component(rect(0, 0, 13, 6), 2, (6, 6));
        let sizes = |resolution| -> Vec<_> {
            component
                .bands(resolution)
                .map(|band| {
                    (
                        band.rect.width(),
                        band.rect.height(),
                        band.plane_origin.0,
                        band.plane_origin.1,
                    )
                })
                .collect()
        };
        assert_eq!(sizes(0), [(4, 2, 0, 0)]);
        assert_eq!(sizes(1), [(3, 2, 4, 0), (4, 1, 0, 2), (3, 1, 4, 2)]);
        assert_eq!(sizes(2), [(6, 3, 7, 0), (7, 3, 0, 3), (6, 3, 7, 3)]);
    }

    /// The bands of an odd-origin component hold the samples whose absolute
    /// coordinate has their parity: of columns 3 to 9, 4, 6 and 8 are low.
    #[test]
    fn band_parity_follows_absolute_coordinates() {
        let component = component(rect(3, 0, 10, 1), 1, (6, 6));
        let low = component.bands(0).next().unwrap();
        let high = component.bands(1).next().unwrap();
        assert_eq!((low.rect.x0, low.rect.x1), (2, 5));
        assert_eq!((high.rect.x0, high.rect.x1), (1, 5));
    }

    #[test]
    fn thirty_two_levels_reduce_the_largest_extent_to_one_sample() {
        let extent = u64::from(u32::MAX);
        let component = component(rect(0, 0, extent, 1), 32, (10, 2));
        assert_eq!(component.resolution(0), rect(0, 0, 1, 1));
        assert_eq!(component.resolution(32), component.rect);
        assert_eq!(component.precincts(32).width(), 1 << 17);
        let band = component.bands(1).next().unwrap();
        assert_eq!(band.rect.width(), 1);
    }

    /// Precinct 1 of a 40000-column resolution starts at column 32768, which
    /// is column 16384 of its bands, and holds the remaining 3616 of them.
    #[test]
    fn a_wide_resolution_has_several_default_precincts() {
        let component = component(rect(0, 0, 40_000, 3), 1, (6, 6));
        assert_eq!(component.precincts(1), rect(0, 0, 2, 1));
        assert_eq!(component.precincts(0), rect(0, 0, 1, 1));
        let band = component.bands(1).next().unwrap();
        let first = component.code_blocks(1, (0, 0), &band);
        let second = component.code_blocks(1, (1, 0), &band);
        assert_eq!((first.cells.width(), second.cells.width()), (256, 57));
        assert_eq!(second.iter().next().unwrap().x0, 16_384);
        assert_eq!(second.iter().last().unwrap(), rect(19_968, 0, 20_000, 2));
        assert_eq!(component.band_code_blocks(1, &band), 313);
        assert_eq!(
            component.precinct_position(1, (1, 0), (3, 1), (0, 0)),
            (98_304, 0)
        );
    }

    #[test]
    fn code_blocks_cover_a_band_in_raster_order() {
        let component = component(rect(0, 0, 9, 6), 0, (3, 2));
        let band = component.bands(0).next().unwrap();
        let blocks: Vec<_> = component.code_blocks(0, (0, 0), &band).iter().collect();
        assert_eq!(
            blocks,
            [
                rect(0, 0, 8, 4),
                rect(8, 0, 9, 4),
                rect(0, 4, 8, 6),
                rect(8, 4, 9, 6)
            ]
        );
    }
}
