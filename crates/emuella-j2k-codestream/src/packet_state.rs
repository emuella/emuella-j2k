//! Bounds on the memory that packet parsing holds.
//!
//! The parser keeps state for every sub-band, precinct and code-block of
//! every component of a tile before it reads the tile's first packet header.
//! A few header bytes can declare any amount of it, so its bytes are worked
//! out from the declared geometry first. [`check_tile`] holds one tile to
//! [`MAX_PACKET_STATE_BYTES`] wherever a tile's packets are parsed, and
//! [`tile_workers`] holds the tiles decoded at once to the same bytes in all.
//! A [`SignallingBudget`] holds, over all of a codestream's tiles, the walks
//! that parse packets only to classify the codestream.
//!
//! The bytes are those of the parser's own types and of their allocations.
//! What parsing adds for coded data, such as a code-block's contributions,
//! grows with the codestream instead.

use super::*;

/// Most bytes of packet state that a decode holds at once, 2 GiB, whether for
/// one tile or for several tiles decoded together.
///
/// A tile of 256 Mi samples, the most that a request decodes unless its
/// caller allows more, stays below it in components of at least 4096 samples
/// a side with five decomposition levels, in square code-blocks of any size,
/// where its precincts are at least 16 samples a side in every resolution.
/// The same samples in many small or thin components take more, since each
/// component has sub-bands and precincts of its own.
pub(super) const MAX_PACKET_STATE_BYTES: u64 = 2 << 30;

/// Bytes of packet state that a walk may set up in all, besides
/// [`SIGNALLING_WALK_BYTES_PER_BYTE`] for each byte of the codestream.
#[cfg(feature = "std")]
const SIGNALLING_WALK_BYTES: u64 = 192 << 20;

/// See [`SIGNALLING_WALK_BYTES`]. A code-block takes about 45 bytes, and an
/// ordinary one several bytes of the codestream.
#[cfg(feature = "std")]
const SIGNALLING_WALK_BYTES_PER_BYTE: u64 = 64;

const fn size<T>() -> u64 {
    size_of::<T>() as u64
}

/// Bytes that an allocation of `count` values of `size` bytes takes: a
/// general-purpose allocator adds a header of eight bytes, and rounds up to
/// 16 bytes and to no less than 32. An empty vector allocates nothing.
pub(super) fn allocation(count: u64, size: u64) -> u64 {
    match count.saturating_mul(size) {
        0 => 0,
        bytes => (bytes.saturating_add(23) & !15).max(32),
    }
}

/// Bytes that a tag tree over `columns` by `rows` code-blocks allocates.
fn tag_tree_bytes(mut columns: u64, mut rows: u64) -> u64 {
    let (mut levels, mut bytes) = (1, 0_u64);
    loop {
        bytes = bytes.saturating_add(allocation(
            columns.saturating_mul(rows),
            size::<TagTreeNode>(),
        ));
        if columns <= 1 && rows <= 1 {
            return bytes.saturating_add(allocation(levels, size::<TagTreeLevel>()));
        }
        levels += 1;
        columns = columns.div_ceil(2);
        rows = rows.div_ceil(2);
    }
}

/// The first, an inner and the last of `count` rows or columns of precincts,
/// with how many each stands for: the inner ones are whole, so they hold
/// equally many code-blocks.
fn ends_and_inner(count: u32) -> impl Iterator<Item = (u32, u64)> {
    [
        (0, count.min(1)),
        (1, count.saturating_sub(2)),
        (count.saturating_sub(1), u32::from(count > 1)),
    ]
    .into_iter()
    .filter(|(_, times)| *times != 0)
    .map(|(index, times)| (index, u64::from(times)))
}

impl Part1SubbandTopology {
    /// Columns and rows of code-blocks in `bounds`, none of whose sides
    /// exceeds 2^32.
    fn code_blocks(
        self,
        bounds: Part1GridRect,
        coding_style: CodingStyleMarker,
    ) -> Result<(u64, u64)> {
        let (width, height) = self.code_block_dimensions(coding_style)?;
        let blocks = self.code_block_range(bounds, width, height)?;
        blocks
            .end_x
            .checked_sub(blocks.first_x)
            .zip(blocks.end_y.checked_sub(blocks.first_y))
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// Bytes that this sub-band's [`DefaultPrecinctSubband`] allocates.
    fn state_bytes(
        self,
        resolution: &Part1ResolutionTopology,
        coding_style: CodingStyleMarker,
    ) -> Result<u64> {
        let (columns, rows) = self.code_blocks(self.bounds, coding_style)?;
        let blocks = columns.saturating_mul(rows);
        // `included`, `l_block`, `coding_passes`, `first_non_empty_ht_set`,
        // `mixed_ht_coded` and `missing_most_significant_bitplanes`.
        let mut bytes = [
            size::<bool>(),
            size::<u8>(),
            size::<u16>(),
            size::<Option<u16>>(),
            size::<Option<bool>>(),
            size::<u8>(),
        ]
        .into_iter()
        .fold(0_u64, |bytes, size| {
            bytes.saturating_add(allocation(blocks, size))
        });
        bytes = bytes.saturating_add(allocation(
            resolution.precinct_count.into(),
            size::<DefaultPrecinctSubbandState>(),
        ));
        for (row, times_down) in ends_and_inner(resolution.precinct_rows) {
            for (column, times_across) in ends_and_inner(resolution.precinct_cols) {
                let index = row
                    .checked_mul(resolution.precinct_cols)
                    .and_then(|index| index.checked_add(column))
                    .ok_or(CodestreamError::SizeOverflow)?;
                let bounds =
                    self.precinct_bounds(resolution.precinct(index)?, resolution.resolution);
                let (columns, rows) = self.code_blocks(bounds, coding_style)?;
                if columns != 0 && rows != 0 {
                    // One tree for inclusion and one for missing bit-planes.
                    bytes = bytes.saturating_add(
                        tag_tree_bytes(columns, rows)
                            .saturating_mul(2 * times_down)
                            .saturating_mul(times_across),
                    );
                }
            }
        }
        Ok(bytes)
    }
}

/// Bytes that the sub-bands of one tile-component hold: some for each
/// sub-band even without a sample, which bounds the counting itself.
fn subband_bytes(topology: &Part1PrecinctTopology, coding_style: CodingStyleMarker) -> Result<u64> {
    let subbands = match &topology.decomposition {
        Some(decomposition) => decomposition.bands().len() as u64,
        None => 1 + 3 * u64::from(coding_style.decomposition_levels),
    };
    let mut bytes = allocation(subbands, size::<DefaultPrecinctSubband>());
    for resolution in 0..=coding_style.decomposition_levels {
        let precincts = topology.resolution(resolution)?;
        for subband in topology.subbands(resolution)? {
            bytes = bytes.saturating_add(subband.state_bytes(precincts, coding_style)?);
        }
    }
    Ok(bytes)
}

/// Bytes that one tile-component's packet state takes: its sub-bands, its
/// topology and what the packet schedule keeps for each precinct. That is one
/// byte for each layer and, in a spatial progression, a list of the precincts
/// in a vector that may have grown to twice its length, with as much again to
/// sort it.
fn component_bytes(
    topology: &Part1PrecinctTopology,
    coding_style: CodingStyleMarker,
) -> Result<u64> {
    let precincts = topology
        .resolutions
        .iter()
        .fold(0_u64, |count, resolution| {
            count.saturating_add(resolution.precinct_count.into())
        });
    let scheduled = 3 * size::<SpatialPrecinct>() + u64::from(coding_style.layers);
    Ok([
        size::<Part1PrecinctTopology>(),
        size::<DefaultPrecinctComponentState>(),
        allocation(
            topology.resolutions.len() as u64,
            size::<Part1ResolutionTopology>(),
        ),
        precincts.saturating_mul(scheduled),
    ]
    .into_iter()
    .fold(subband_bytes(topology, coding_style)?, u64::saturating_add))
}

/// Bytes that the packet state of `tile` takes, whose components have
/// `styles` and `decompositions`, and the lists of sub-bands of the latter.
/// Once they exceed `bound`, what is left is not counted.
fn tile_bytes(
    siz: &SizMarker,
    tile: TileRect,
    styles: &[CodingStyleMarker],
    decompositions: &mut TileDecompositions<'_>,
    bound: u64,
) -> Result<u64> {
    let mut total = 0_u64;
    let mut previous = None;
    for ((index, component), style) in (0..=u16::MAX).zip(&siz.components).zip(styles) {
        let decomposition = decompositions.get(index)?;
        // Components usually share their geometry with the one before.
        // `decompositions` keeps each structure at one address.
        let geometry = (
            component.horizontal_separation,
            component.vertical_separation,
            style,
            decomposition.as_ref().map(Arc::as_ptr),
        );
        let bytes = match previous {
            Some((shared, bytes)) if shared == geometry => bytes,
            _ => component_bytes(
                &Part1PrecinctTopology::with_decomposition(
                    siz,
                    tile,
                    index,
                    *style,
                    decomposition,
                )?,
                *style,
            )?,
        };
        previous = Some((geometry, bytes));
        total = total.saturating_add(bytes);
        if total > bound {
            break;
        }
    }
    Ok(total.saturating_add(decompositions.bytes()))
}

/// Refuse a tile whose packet state would take more than
/// [`MAX_PACKET_STATE_BYTES`], before any state of its precincts and
/// code-blocks is allocated. The sub-bands of its arbitrary decompositions are
/// listed first, within the bound on those that a codestream's headers count.
/// Returns the bytes.
pub(super) fn check_tile(
    siz: &SizMarker,
    tile: TileRect,
    styles: &[CodingStyleMarker],
    decompositions: &mut TileDecompositions<'_>,
) -> Result<u64> {
    let bytes = tile_bytes(siz, tile, styles, decompositions, MAX_PACKET_STATE_BYTES)?;
    if bytes > MAX_PACKET_STATE_BYTES {
        return Err(unsupported(
            None,
            Some(Marker::Cod),
            UnsupportedConstruct::PacketDecode,
            "a tile's packet state is bounded to 2 GiB",
        ));
    }
    Ok(bytes)
}

/// The most of `tiles`, at least one, to decode at once, so that the packet
/// state held at once stays within [`MAX_PACKET_STATE_BYTES`].
///
/// `structure` gives the coding styles and the decompositions of a tile's
/// components. A tile that [`check_tile`] refuses, or whose structure does
/// not resolve, holds no packet state, and is left for its decode to refuse.
#[cfg(feature = "std")]
pub(super) fn tile_workers<'a>(
    siz: &SizMarker,
    tiles: impl ExactSizeIterator<Item = TileRect>,
    mut structure: impl FnMut(TileRect) -> Result<(Vec<CodingStyleMarker>, TileDecompositions<'a>)>,
) -> usize {
    let count = tiles.len().max(1);
    let (mut total, mut largest) = (0_u64, 1_u64);
    for tile in tiles {
        let bytes = structure(tile).and_then(|(styles, mut decompositions)| {
            tile_bytes(
                siz,
                tile,
                &styles,
                &mut decompositions,
                MAX_PACKET_STATE_BYTES,
            )
        });
        if let Ok(bytes) = bytes
            && bytes <= MAX_PACKET_STATE_BYTES
        {
            total = total.saturating_add(bytes);
            largest = largest.max(bytes);
        }
    }
    if total <= MAX_PACKET_STATE_BYTES {
        return count;
    }
    usize::try_from(MAX_PACKET_STATE_BYTES / largest)
        .unwrap_or(usize::MAX)
        .clamp(1, count)
}

/// The packet state that a walk over a codestream's tiles may still set up
/// when it only classifies the codestream: whether its packets contradict its
/// signalling, or whether they lie in the HTJ2K lossless profile.
///
/// Such a walk runs before any request exists, so nothing else bounds it, and
/// each tile costs the codestream as little as fifteen bytes. A codestream
/// holds a byte or more for most of its code-blocks, so the budget grows with
/// its length and covers the walk of any ordinary one.
#[cfg(feature = "std")]
pub(super) struct SignallingBudget {
    remaining: u64,
}

#[cfg(feature = "std")]
impl SignallingBudget {
    pub(super) fn new(codestream_bytes: usize) -> Self {
        Self {
            remaining: (codestream_bytes as u64)
                .saturating_mul(SIGNALLING_WALK_BYTES_PER_BYTE)
                .saturating_add(SIGNALLING_WALK_BYTES),
        }
    }

    /// Take the bytes of `tile`, or return `false` when the budget does not
    /// hold them. Neither walk enters a codestream with an arbitrary
    /// decomposition, so its sub-bands are those of Part 1.
    pub(super) fn take(
        &mut self,
        siz: &SizMarker,
        tile: TileRect,
        styles: &[CodingStyleMarker],
    ) -> Result<bool> {
        let part1 = &mut TileDecompositions::new(None, tile.tile_index);
        let bytes = tile_bytes(siz, tile, styles, part1, self.remaining)?;
        let left = self.remaining.checked_sub(bytes);
        self.remaining = left.unwrap_or(0);
        Ok(left.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two components, the second at half the horizontal resolution, on a
    /// grid of tiles whose origins and that of the image are offset.
    fn siz(side: u32, tile_side: u32) -> SizMarker {
        let component = |horizontal_separation| ComponentParameters {
            bits_per_sample: 8,
            signed: false,
            horizontal_separation,
            vertical_separation: 1,
        };
        SizMarker {
            capabilities: 0x4000,
            reference_grid_width: side,
            reference_grid_height: side,
            image_origin_x: 13,
            image_origin_y: 7,
            tile_width: tile_side,
            tile_height: tile_side,
            tile_origin_x: 5,
            tile_origin_y: 3,
            components: vec![component(1), component(2)],
        }
    }

    fn style(levels: u8, block: u8, precinct: u8) -> CodingStyleMarker {
        CodingStyleMarker {
            entropy_coder: EntropyCoder::HtBlockCoding,
            sop_markers: false,
            eph_markers: false,
            progression_order: ProgressionOrder::Lrcp,
            layers: 1,
            multiple_component_transform: false,
            decomposition_levels: levels,
            code_block_width_exponent: block,
            code_block_height_exponent: block,
            code_block_style: 0x40,
            transform: WaveletTransform::Reversible53,
            precincts_declared: precinct < 15,
            precinct_width_exponent: Some(precinct),
            precinct_height_exponent: Some(precinct),
            precinct_exponents: [precinct << 4 | precinct; 33],
        }
    }

    fn quantization(style: CodingStyleMarker) -> ComponentQuantization {
        ComponentQuantization {
            style: transform::QuantizationStyle::NoQuantization,
            guard_bits: 1,
            steps: vec![
                transform::IrreversibleQuantizationStep::new(8, 0).unwrap();
                1 + 3 * usize::from(style.decomposition_levels)
            ],
        }
    }

    /// Bytes of the allocation that `values` holds.
    fn held<T>(values: &Vec<T>) -> u64 {
        allocation(values.capacity() as u64, size::<T>())
    }

    /// Bytes of every allocation that the sub-bands of a component hold.
    fn held_by_subbands(subbands: &Vec<DefaultPrecinctSubband>) -> u64 {
        let tree = |tree: &TagTree| {
            held(&tree.levels)
                + tree
                    .levels
                    .iter()
                    .map(|level| held(&level.nodes))
                    .sum::<u64>()
        };
        held(subbands)
            + subbands
                .iter()
                .map(|subband| {
                    held(&subband.precincts)
                        + subband
                            .precincts
                            .iter()
                            .flat_map(|precinct| [&precinct.inclusion, &precinct.missing_bitplanes])
                            .flatten()
                            .map(tree)
                            .sum::<u64>()
                        + held(&subband.included)
                        + held(&subband.l_block)
                        + held(&subband.coding_passes)
                        + held(&subband.first_non_empty_ht_set)
                        + held(&subband.mixed_ht_coded)
                        + held(&subband.missing_most_significant_bitplanes)
                })
                .sum::<u64>()
    }

    #[test]
    fn the_bytes_counted_are_those_that_the_packet_parser_allocates() {
        let siz = siz(301, 90);
        for (levels, block, precinct) in [
            (0, 6, 15),
            (0, 2, 0),
            (0, 3, 1),
            (2, 3, 15),
            (3, 4, 5),
            (5, 6, 2),
            (5, 2, 6),
            (32, 2, 15),
        ] {
            let style = style(levels, block, precinct);
            for tile in tile_rects_for_siz(&siz).unwrap() {
                for component in 0..2 {
                    let topology =
                        Part1PrecinctTopology::new(&siz, tile, component, style).unwrap();
                    let state = default_precinct_subbands(
                        &topology,
                        style,
                        &quantization(style),
                        None,
                        PacketBitplaneDomain::ClassicCoefficientStore,
                    )
                    .unwrap();
                    assert_eq!(
                        subband_bytes(&topology, style).unwrap(),
                        held_by_subbands(&state),
                        "{levels} {block} {precinct} {tile:?} {component}"
                    );
                }
            }
        }
    }

    /// An arbitrary decomposition has as many sub-bands as it lists.
    #[test]
    fn the_bytes_counted_cover_an_arbitrary_decomposition() {
        let siz = siz(301, 90);
        let decomposition = crate::part2::decomposition::tests::three_levels();
        assert_eq!(decomposition.bands().len(), 15);
        for (block, precinct) in [(3, 15), (2, 5), (4, 6)] {
            let style = style(3, block, precinct);
            let mut quantization = quantization(style);
            quantization.steps.resize(15, quantization.steps[0]);
            for tile in tile_rects_for_siz(&siz).unwrap() {
                let topology = Part1PrecinctTopology::with_decomposition(
                    &siz,
                    tile,
                    1,
                    style,
                    Some(decomposition.clone()),
                )
                .unwrap();
                let state = default_precinct_subbands(
                    &topology,
                    style,
                    &quantization,
                    None,
                    PacketBitplaneDomain::ClassicCoefficientStore,
                )
                .unwrap();
                assert_eq!(
                    subband_bytes(&topology, style).unwrap(),
                    held_by_subbands(&state),
                    "{block} {precinct} {tile:?}"
                );
            }
        }
    }

    /// Components with one coding style and sampling may still have different
    /// sub-bands, and a structure's list is held once.
    #[test]
    fn like_components_are_counted_by_their_own_decompositions() {
        use crate::part2_fixture::{COC, COD, DFS, Headers, QCD, cod};
        // Two levels, split both ways or across: seven sub-bands or three.
        let input = Headers::new(0x8020)
            .main(COD, cod(0, 0, 0, 0x81, 1))
            .main(COC, [1, 0, 0x82, 4, 4, 0, 1])
            .main(QCD, [0x40, 64, 72, 72, 72, 72, 72, 72])
            .main(DFS, [1, 2, 0x50])
            .main(DFS, [2, 2, 0xa0])
            .bytes();
        let source = GeneralPart1Source::open(
            source::SliceSource::new(&input),
            Part1SourceIndexLimits::default(),
        )
        .unwrap();
        let parsed = source.codestream();
        let scope = CodestreamPacketScope::new(source.header_bytes(), parsed, None);
        let state = &scope.effective_headers().unwrap().state;
        let tile = tile_rects(parsed).unwrap()[0];
        let styles = vec![style(2, 4, 15); 3];
        let decompositions = || TileDecompositions::new(state.decompositions.as_ref(), 0);
        let mut lists = decompositions();
        let each = [0, 1, 2].map(|component| {
            let decomposition = lists.get(component).unwrap();
            let count = decomposition.as_ref().unwrap().bands().len();
            assert_eq!(count, [7, 3, 7][usize::from(component)]);
            let style = styles[0];
            let topology = Part1PrecinctTopology::with_decomposition(
                &parsed.siz,
                tile,
                component,
                style,
                decomposition,
            );
            component_bytes(&topology.unwrap(), style).unwrap()
        });
        assert!(each[1] < each[0]);
        assert_eq!(each[2], each[0]);
        assert_ne!(lists.bytes(), 0);
        assert_eq!(
            tile_bytes(&parsed.siz, tile, &styles, &mut decompositions(), u64::MAX).unwrap(),
            each.iter().sum::<u64>() + lists.bytes()
        );
    }

    /// Bytes of a tile whose components have one style.
    fn bytes(siz: &SizMarker, style: CodingStyleMarker) -> u64 {
        let tile = tile_rects_for_siz(siz).unwrap()[0];
        let styles = vec![style; siz.components.len()];
        tile_bytes(siz, tile, &styles, &mut part1(), u64::MAX).unwrap()
    }

    /// Every component has the sub-bands of Part 1.
    fn part1() -> TileDecompositions<'static> {
        TileDecompositions::new(None, 0)
    }

    /// The `side` by `side` image of one tile with `count` like components.
    fn like(side: u32, count: usize) -> SizMarker {
        let mut siz = siz(side, side);
        siz.image_origin_x = 0;
        siz.image_origin_y = 0;
        siz.tile_origin_x = 0;
        siz.tile_origin_y = 0;
        siz.components = vec![siz.components[0]; count];
        siz
    }

    #[test]
    fn a_tile_is_refused_above_the_bound_only() {
        let style = style(0, 2, 15);
        let one = bytes(&like(1 << 12, 1), style);
        let fits = usize::try_from(MAX_PACKET_STATE_BYTES / one).unwrap();
        for (count, admitted) in [(1, true), (fits, true), (fits + 1, false)] {
            let siz = like(1 << 12, count);
            let tile = tile_rects_for_siz(&siz).unwrap()[0];
            let result = check_tile(&siz, tile, &vec![style; count], &mut part1());
            assert_eq!(result.is_ok(), admitted, "{count}: {result:?}");
        }
    }

    /// Tiles of 256 Mi samples, the most that a request decodes by default,
    /// stay within the bound in small code-blocks and in small precincts, in
    /// components of at least 4096 samples a side, wherever they start.
    #[test]
    fn a_tile_of_the_most_samples_decoded_fits_in_small_code_blocks_and_precincts() {
        assert_eq!(MAX_PACKET_STATE_BYTES, 2 << 30);
        for (block, precinct, gibibytes) in [
            (6, 15, 0.01),
            (6, 8, 0.01),
            (5, 7, 0.04),
            (4, 5, 0.26),
            (4, 4, 1.0),
            (2, 15, 0.7),
            (2, 4, 1.9),
        ] {
            for (width, height, count) in [
                (1 << 14, 1 << 14, 1),
                (1 << 13, 1 << 13, 4),
                (1 << 12, 1 << 12, 16),
                (1 << 14, 1 << 12, 4),
                (1 << 12, 1 << 16, 1),
            ] {
                for origin in [0, 13] {
                    let mut siz = like(1 << 17, count);
                    siz.image_origin_x = origin;
                    siz.image_origin_y = origin;
                    siz.reference_grid_width = origin + width;
                    siz.reference_grid_height = origin + height;
                    let bytes = bytes(&siz, style(5, block, precinct));
                    assert!(
                        bytes as f64 <= gibibytes * f64::from(1 << 30),
                        "{block} {precinct} {width} {height} {origin}: {bytes}"
                    );
                }
            }
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn tiles_decoded_at_once_share_the_bound() {
        let siz = like(1 << 12, 4);
        let tile = tile_rects_for_siz(&siz).unwrap()[0];
        let style = style(0, 2, 15);
        let styles = vec![style; 4];
        let fits = usize::try_from(MAX_PACKET_STATE_BYTES / bytes(&siz, style)).unwrap();
        assert!(fits > 1);
        let workers = |tiles, styles: &dyn Fn() -> Result<Vec<CodingStyleMarker>>| {
            tile_workers(&siz, vec![tile; tiles].into_iter(), |_| {
                Ok((styles()?, part1()))
            })
        };
        for (tiles, expected) in [(1, 1), (fits, fits), (fits + 1, fits), (3 * fits, fits)] {
            assert_eq!(workers(tiles, &|| Ok(styles.clone())), expected, "{tiles}");
        }
        // A tile that its decode refuses holds nothing.
        assert_eq!(
            workers(3 * fits, &|| Err(CodestreamError::SizeOverflow)),
            3 * fits
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn a_walk_takes_its_tiles_from_one_budget() {
        let siz = siz(1 << 10, 1 << 11);
        let tile = tile_rects_for_siz(&siz).unwrap()[0];
        let style = style(1, 3, 15);
        let bytes = bytes(&siz, style);
        let fits = SIGNALLING_WALK_BYTES / bytes;
        let short = ((fits + 1) * bytes - SIGNALLING_WALK_BYTES)
            .div_ceil(SIGNALLING_WALK_BYTES_PER_BYTE) as usize;
        for (length, tiles) in [(0, fits), (short - 1, fits), (short, fits + 1)] {
            let mut budget = SignallingBudget::new(length);
            for _ in 0..tiles {
                assert!(budget.take(&siz, tile, &[style; 2]).unwrap());
            }
            assert!(!budget.take(&siz, tile, &[style; 2]).unwrap(), "{length}");
        }
    }
}
