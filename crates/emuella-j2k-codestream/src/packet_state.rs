//! Bounds on the state that packet parsing holds.
//!
//! The parser keeps state for every code-block and precinct of every
//! component of a tile before it reads the tile's first packet header. A few
//! header bytes can declare any amount of it, so it is counted from the
//! declared geometry first: against [`MAX_TILE_ENTRIES`] wherever a tile's
//! packets are parsed, and against a [`SignallingBudget`] where they are
//! parsed only to check the codestream's Part 15 signalling.
//!
//! An entry is one sub-band, one precinct of a sub-band or one code-block. A
//! code-block takes about 45 bytes, tag trees included.

use super::*;

/// Most entries that one tile's packet state may hold, about 3 GiB: a request
/// decodes at most 256 Mi samples unless its caller allows more, and Part 1's
/// smallest whole code-block, 4 by 4 cut to one row or column by a precinct,
/// holds four.
pub(super) const MAX_TILE_ENTRIES: u64 = 1 << 26;

/// Entries that a signalling walk may hold in all besides one for each byte
/// of the codestream.
const SIGNALLING_WALK_ENTRIES: u64 = 1 << 22;

impl Part1SubbandTopology {
    /// Code-blocks of the sub-band, none of whose sides exceeds 2^32.
    fn code_block_count(self, coding_style: CodingStyleMarker) -> Result<u64> {
        let (width, height) = self.code_block_dimensions(coding_style)?;
        let blocks = self.code_block_range(self.bounds, width, height)?;
        blocks
            .end_x
            .checked_sub(blocks.first_x)
            .zip(blocks.end_y.checked_sub(blocks.first_y))
            .and_then(|(columns, rows)| columns.checked_mul(rows))
            .ok_or(CodestreamError::SizeOverflow)
    }
}

/// Entries of one tile-component's packet state: at least one for each
/// sub-band, which bounds the counting itself.
fn component_entries(
    topology: &Part1PrecinctTopology,
    coding_style: CodingStyleMarker,
) -> Result<u64> {
    let mut entries = match &topology.decomposition {
        Some(decomposition) => decomposition.bands().len() as u64,
        None => 1 + 3 * u64::from(coding_style.decomposition_levels),
    };
    for resolution in 0..=coding_style.decomposition_levels {
        let precincts = u64::from(topology.resolution(resolution)?.precinct_count);
        for subband in topology.subbands(resolution)? {
            entries = subband
                .code_block_count(coding_style)?
                .checked_add(precincts)
                .and_then(|added| entries.checked_add(added))
                .ok_or(CodestreamError::SizeOverflow)?;
        }
    }
    Ok(entries)
}

/// Refuse a tile whose packet state would hold more than
/// [`MAX_TILE_ENTRIES`], before any of it is allocated.
pub(super) fn check_tile(
    topologies: &[Part1PrecinctTopology],
    styles: &[CodingStyleMarker],
) -> Result<()> {
    let mut entries = 0_u64;
    for (topology, style) in topologies.iter().zip(styles) {
        entries = entries.saturating_add(component_entries(topology, *style)?);
        if entries > MAX_TILE_ENTRIES {
            return Err(unsupported(
                None,
                Some(Marker::Cod),
                UnsupportedConstruct::PacketDecode,
                "a tile's packet state is bounded to 64 Mi code-blocks, precincts and sub-bands",
            ));
        }
    }
    Ok(())
}

/// The packet state that a walk over a codestream's tiles may still set up
/// when it only looks for signalling that the packets contradict.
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
            remaining: SIGNALLING_WALK_ENTRIES.saturating_add(codestream_bytes as u64),
        }
    }

    /// Take the entries of `tile`, or return `false` when the budget does not
    /// hold them.
    pub(super) fn take(
        &mut self,
        siz: &SizMarker,
        tile: TileRect,
        styles: &[CodingStyleMarker],
    ) -> Result<bool> {
        for (component, style) in (0..=u16::MAX).zip(styles) {
            let topology = Part1PrecinctTopology::new(siz, tile, component, *style)?;
            match self
                .remaining
                .checked_sub(component_entries(&topology, *style)?)
            {
                Some(remaining) => self.remaining = remaining,
                None => return Ok(false),
            }
        }
        Ok(true)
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

    #[test]
    fn entries_count_the_state_that_the_packet_parser_sets_up() {
        let siz = siz(301, 90);
        for (levels, block, precinct) in [(0, 6, 15), (2, 3, 15), (3, 4, 5), (5, 6, 2), (32, 2, 15)]
        {
            let style = style(levels, block, precinct);
            let quantization = ComponentQuantization {
                style: transform::QuantizationStyle::NoQuantization,
                guard_bits: 1,
                steps: vec![
                    transform::IrreversibleQuantizationStep::new(8, 0).unwrap();
                    1 + 3 * usize::from(levels)
                ],
            };
            for tile in tile_rects_for_siz(&siz).unwrap() {
                for component in 0..2 {
                    let topology =
                        Part1PrecinctTopology::new(&siz, tile, component, style).unwrap();
                    let state = default_precinct_subbands(
                        &topology,
                        style,
                        &quantization,
                        None,
                        PacketBitplaneDomain::ClassicCoefficientStore,
                    )
                    .unwrap();
                    let held = state
                        .iter()
                        .map(|subband| subband.precincts.len() + subband.included.len())
                        .sum::<usize>();
                    // Sub-bands count even in resolutions without a sample.
                    assert_eq!(
                        component_entries(&topology, style).unwrap(),
                        (quantization.steps.len() + held) as u64,
                        "{levels} {block} {precinct} {tile:?} {component}"
                    );
                }
            }
        }
    }

    /// An arbitrary decomposition has as many sub-bands as it lists.
    #[test]
    fn entries_count_the_sub_bands_of_an_arbitrary_decomposition() {
        let siz = siz(301, 90);
        let decomposition = crate::part2::decomposition::tests::three_levels();
        let quantization = ComponentQuantization {
            style: transform::QuantizationStyle::NoQuantization,
            guard_bits: 1,
            steps: vec![transform::IrreversibleQuantizationStep::new(8, 0).unwrap(); 15],
        };
        for (block, precinct) in [(3, 15), (2, 5), (4, 6)] {
            let style = style(3, block, precinct);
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
                let held = state
                    .iter()
                    .map(|subband| subband.precincts.len() + subband.included.len())
                    .sum::<usize>();
                assert_eq!(
                    component_entries(&topology, style).unwrap(),
                    (quantization.steps.len() + held) as u64
                );
            }
        }
    }

    #[test]
    fn a_tile_is_refused_above_the_bound_only() {
        let siz = siz(1 << 13, 1 << 14);
        let tile = tile_rects_for_siz(&siz).unwrap()[0];
        let style = style(0, 2, 15);
        let topology = Part1PrecinctTopology::new(&siz, tile, 0, style).unwrap();
        let entries = component_entries(&topology, style).unwrap();
        // 2^11 columns and rows, less those left of and above the origin, in
        // one sub-band and one precinct.
        assert_eq!(entries, (2048 - 3) * (2048 - 1) + 2);
        let fits = usize::try_from(MAX_TILE_ENTRIES / entries).unwrap();
        for (count, admitted) in [(1, true), (fits, true), (fits + 1, false)] {
            let result = check_tile(&vec![topology.clone(); count], &vec![style; count]);
            assert_eq!(result.is_ok(), admitted, "{count}: {result:?}");
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn a_signalling_walk_takes_its_tiles_from_one_budget() {
        let siz = siz(1 << 10, 1 << 11);
        let tile = tile_rects_for_siz(&siz).unwrap()[0];
        let styles = [style(1, 3, 15); 2];
        let entries = (0..2)
            .zip(styles)
            .map(|(component, style)| {
                let topology = Part1PrecinctTopology::new(&siz, tile, component, style).unwrap();
                component_entries(&topology, style).unwrap()
            })
            .sum::<u64>();
        let fits = SIGNALLING_WALK_ENTRIES / entries;
        let short = usize::try_from((fits + 1) * entries - SIGNALLING_WALK_ENTRIES).unwrap();
        for (bytes, tiles) in [(0, fits), (short - 1, fits), (short, fits + 1)] {
            let mut budget = SignallingBudget::new(bytes);
            for _ in 0..tiles {
                assert!(budget.take(&siz, tile, &styles).unwrap());
            }
            assert!(!budget.take(&siz, tile, &styles).unwrap(), "{bytes}");
        }
    }
}
