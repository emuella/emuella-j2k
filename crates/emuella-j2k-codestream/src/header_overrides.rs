//! The marker segments by which one header overrides the coding style or the
//! quantisation of single components, and the check that every tile-component
//! has as many quantisation steps as sub-bands.
//!
//! A small header can make many tiles of many components. A component's
//! override is therefore found in a table, and the components that a tile does
//! not name are checked together, by the numbers that decide the result.

use super::part2::decomposition::Counter;
use super::{
    CodingStyleMarker, ComponentCodingStyleMarker, ComponentQuantizationDeclaration,
    EffectiveHeaderState, MainHeaderState, QuantizationDeclaration, Result, TileHeaderState,
    coding_style_subband_count, invalid, transform,
};
use super::{HeaderItems, HeaderList, HeaderMap};
use alloc::vec::Vec;
use core::ops::Deref;

/// A marker segment for one component.
pub(super) trait ForComponent {
    fn component(&self) -> u16;
}

impl ForComponent for ComponentCodingStyleMarker {
    fn component(&self) -> u16 {
        self.component_index
    }
}

impl ForComponent for ComponentQuantizationDeclaration {
    fn component(&self) -> u16 {
        self.component_index
    }
}

/// One header's COC or QCC marker segments, at most one for a component, in
/// the order of the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ComponentOverrides<T> {
    segments: Vec<T>,
    /// Where in `segments` that of each component is.
    places: HeaderMap<u16, usize>,
}

impl<T> Default for ComponentOverrides<T> {
    fn default() -> Self {
        Self {
            segments: Vec::new(),
            places: HeaderMap::default(),
        }
    }
}

impl<T: ForComponent> ComponentOverrides<T> {
    /// Add `segment`, or return `false` when its component has one.
    pub(super) fn insert(&mut self, segment: T) -> Result<bool> {
        let component = segment.component();
        if self.overrides(component) {
            return Ok(false);
        }
        self.places.insert_once(component, self.segments.len())?;
        self.segments.try_append_one(segment)?;
        Ok(true)
    }

    pub(super) fn get(&self, component: u16) -> Option<&T> {
        self.places
            .get(&component)
            .map(|place| &self.segments[*place])
    }

    pub(super) fn into_segments(self) -> Vec<T> {
        self.segments
    }

    pub(super) fn overrides(&self, component: u16) -> bool {
        self.places.get(&component).is_some()
    }
}

impl<T> Deref for ComponentOverrides<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.segments
    }
}

impl TileHeaderState {
    /// The components that this tile's COC and QCC marker segments name, each
    /// once.
    fn named(&self) -> impl Iterator<Item = u16> + '_ {
        let quantised = self.qcc.iter().map(ForComponent::component);
        self.coc
            .iter()
            .map(ForComponent::component)
            .chain(quantised.filter(|component| !self.coc.overrides(*component)))
    }

    fn names(&self, component: u16) -> bool {
        self.coc.overrides(component) || self.qcc.overrides(component)
    }
}

/// How many sub-bands the tile-components have that use each main-header
/// declaration with steps for one of them.
#[derive(Default)]
pub(super) struct Served {
    /// The most of those looked at so far, by the offset of the marker segment.
    most: HeaderMap<usize, usize>,
    /// The tiles whose components were checked together and that have no QCD.
    /// Under `Some`, those whose COD gives that many sub-bands, and under
    /// `None` those without a COD.
    tiles: HeaderMap<Option<usize>, Tiles>,
}

/// Tiles that leave the same style to the components that they do not name.
#[derive(Default)]
struct Tiles {
    count: usize,
    /// How many of them name each component.
    naming: HeaderMap<u16, usize>,
}

impl Served {
    /// Raise what `declaration` serves to `subbands`.
    fn raise(&mut self, declaration: &QuantizationDeclaration, subbands: usize) -> Result<()> {
        if declaration.serves_tiles {
            let most = self.most.get_or_default(declaration.marker_offset)?;
            *most = subbands.max(*most);
        }
        Ok(())
    }

    /// Count a tile with the components that it names.
    fn count(&mut self, style: Option<usize>, named: impl Iterator<Item = u16>) -> Result<()> {
        let tiles = self.tiles.get_or_default(style)?;
        tiles.count += 1;
        for component in named {
            *tiles.naming.get_or_default(component)? += 1;
        }
        Ok(())
    }

    /// The most sub-bands that each declaration serves, once every tile is
    /// checked, by the offset of its marker segment.
    pub(super) fn finish(
        mut self,
        main: &MainHeaderState,
        inherited: &InheritedComponents,
    ) -> Result<HeaderMap<usize, usize>> {
        let tiles = core::mem::take(&mut self.tiles);
        for qcc in main.qcc.iter().filter(|qcc| qcc.declaration.serves_tiles) {
            let component = qcc.component_index;
            for (style, tiles) in tiles.entries() {
                let looked_at =
                    style.is_none() && inherited.decomposed.binary_search(&component).is_ok();
                let naming = tiles.naming.get(&component).copied().unwrap_or(0);
                if !looked_at && naming < tiles.count {
                    let subbands = inherited.subbands[usize::from(component)];
                    self.raise(&qcc.declaration, style.unwrap_or(subbands))?;
                }
            }
        }
        Ok(self.most)
    }
}

fn too_few_steps(declaration: &QuantizationDeclaration) -> super::CodestreamError {
    invalid(
        Some(declaration.marker_offset),
        Some(declaration.marker),
        if declaration.quantization.style == transform::QuantizationStyle::ScalarDerived {
            super::ResolvedStep::NO_MAGNITUDE_PLANES
        } else {
            "effective quantization declaration does not provide every tile-component subband"
        },
    )
}

/// The components as the main header leaves them to each tile.
///
/// A tile looks singly at those that it names. The others are only counted, by
/// all that its check depends on: the number of their sub-bands, and that of
/// their steps. The exceptions are the components that have an arbitrary
/// decomposition in the tile. A tile looks at each, and [`Counter`] bounds
/// their sub-bands.
pub(super) struct InheritedComponents {
    components: u16,
    /// Those with an arbitrary decomposition by the main header, which they
    /// have in every tile without a COD.
    decomposed: Vec<u16>,
    /// Sub-bands of each component by the main header.
    subbands: Vec<usize>,
    /// How many of those that are not in `decomposed` have each number of
    /// sub-bands, and how many of them without a main QCC do.
    by_subbands: Vec<(usize, usize)>,
    by_subbands_under_qcd: Vec<(usize, usize)>,
    /// Those of them that have fewer steps than sub-bands.
    short: Vec<u16>,
    /// How many of all components have each number of steps.
    by_steps: Vec<(usize, usize)>,
}

/// Which components a tile looks at one by one, besides those that it names,
/// and what the others have.
#[derive(Clone, Copy)]
enum Unnamed {
    /// Every component: the tile's COD gives them arbitrary decompositions.
    Single,
    /// None: the tile's COD gives all of them this many sub-bands.
    Alike(usize),
    /// Those in `decomposed`: the tile has no COD.
    AsMain,
}

fn add_one(counts: &mut HeaderMap<usize, usize>, number: usize) -> Result<()> {
    *counts.get_or_default(number)? += 1;
    Ok(())
}

// Keep the main totals in order so a tile need only skip the counts it exhausts.
fn sorted_counts(counts: HeaderMap<usize, usize>) -> Result<Vec<(usize, usize)>> {
    let mut entries = counts
        .entries()
        .map(|(&key, &value)| (key, value))
        .collect_header()?;
    entries.sort_unstable();
    Ok(entries)
}

/// The first of `counts` that is not only of components counted in `without`.
fn first_left<'a>(
    mut counts: impl Iterator<Item = &'a (usize, usize)>,
    without: &HeaderMap<usize, usize>,
) -> Option<usize> {
    counts
        .find(|(number, count)| without.get(number).copied().unwrap_or(0) < *count)
        .map(|(number, _)| *number)
}

impl InheritedComponents {
    /// `subbands` has the number of each component by the main header.
    pub(super) fn new(
        main: &MainHeaderState,
        counter: &Counter<'_>,
        subbands: Vec<usize>,
    ) -> Result<Self> {
        let mut decomposed = Vec::new();
        let mut short = Vec::new();
        let mut by_subbands = HeaderMap::default();
        let mut by_subbands_under_qcd = HeaderMap::default();
        let mut by_steps = HeaderMap::default();
        for (component, subbands) in (0..).zip(&subbands) {
            let steps = main.quantization(component).subband_count();
            add_one(&mut by_steps, steps)?;
            if counter.structure(None, Some(component)).is_some() {
                decomposed.try_append_one(component)?;
                continue;
            }
            add_one(&mut by_subbands, *subbands)?;
            if !main.qcc.overrides(component) {
                add_one(&mut by_subbands_under_qcd, *subbands)?;
            }
            if steps < *subbands {
                short.try_append_one(component)?;
            }
        }
        Ok(Self {
            components: subbands.len() as u16,
            decomposed,
            by_subbands: sorted_counts(by_subbands)?,
            by_subbands_under_qcd: sorted_counts(by_subbands_under_qcd)?,
            short,
            by_steps: sorted_counts(by_steps)?,
            subbands,
        })
    }

    fn unnamed(tile_index: u16, tile: &TileHeaderState, counter: &Counter<'_>) -> Result<Unnamed> {
        Ok(match tile.cod {
            None => Unnamed::AsMain,
            Some(_) if counter.structure(Some(tile_index), None).is_some() => Unnamed::Single,
            Some(style) => Unnamed::Alike(coding_style_subband_count(style)?),
        })
    }

    /// The components that the tile looks at one by one.
    fn singles<'a>(
        &'a self,
        tile: &'a TileHeaderState,
        unnamed: Unnamed,
    ) -> impl Iterator<Item = u16> + 'a {
        let every = match unnamed {
            Unnamed::Single => 0..self.components,
            _ => 0..0,
        };
        let decomposed = matches!(unnamed, Unnamed::AsMain).then_some(&self.decomposed);
        let others = every.chain(decomposed.into_iter().flatten().copied());
        tile.named()
            .chain(others.filter(|component| !tile.names(*component)))
    }

    /// The components that `tile` names and that it would else not look at if
    /// it has no COD.
    fn part1_named<'a>(&'a self, tile: &'a TileHeaderState) -> impl Iterator<Item = u16> + 'a {
        tile.named()
            .filter(|component| self.decomposed.binary_search(component).is_err())
    }

    /// The most sub-bands of a component that `tile` does not look at singly.
    fn most_subbands(&self, tile: &TileHeaderState, unnamed: Unnamed) -> Result<Option<usize>> {
        Ok(match unnamed {
            Unnamed::Single => None,
            Unnamed::Alike(subbands) => {
                (tile.named().count() < self.subbands.len()).then_some(subbands)
            }
            Unnamed::AsMain => {
                let mut named = HeaderMap::default();
                for component in self.part1_named(tile) {
                    add_one(&mut named, self.subbands[usize::from(component)])?;
                }
                first_left(self.by_subbands.iter().rev(), &named)
            }
        })
    }

    /// The most sub-bands of a component of `tile` that has no QCC there, or
    /// `None` when each has one. `subbands` gives those of one component.
    pub(super) fn most_subbands_without_qcc(
        &self,
        tile_index: u16,
        tile: &TileHeaderState,
        counter: &Counter<'_>,
        subbands: impl Fn(u16) -> Result<usize>,
    ) -> Result<Option<usize>> {
        let unnamed = Self::unnamed(tile_index, tile, counter)?;
        let mut most = self.most_subbands(tile, unnamed)?;
        for component in self.singles(tile, unnamed) {
            if !tile.qcc.overrides(component) {
                most = most.max(Some(subbands(component)?));
            }
        }
        Ok(most)
    }

    /// Check that each component of a tile has a step for each sub-band.
    pub(super) fn check_tile(
        &self,
        state: &EffectiveHeaderState,
        counter: &Counter<'_>,
        tile_index: u16,
        served: &mut Served,
    ) -> Result<()> {
        let remaining = counter.remaining();
        self.check_tile_together(state, counter, tile_index, served)
            .or_else(|error| {
                if error.is_allocation_failure() {
                    return Err(error);
                }
                // Report what the first component that fails does.
                counter.restore(remaining);
                for component in 0..self.components {
                    check_tile_component(state, counter, tile_index, component, served)?;
                }
                Err(error)
            })
    }

    fn check_tile_together(
        &self,
        state: &EffectiveHeaderState,
        counter: &Counter<'_>,
        tile_index: u16,
        served: &mut Served,
    ) -> Result<()> {
        let Some(tile) = state.tiles.get(&tile_index) else {
            return Err(super::CodestreamError::SizeOverflow);
        };
        let unnamed = Self::unnamed(tile_index, tile, counter)?;
        for component in self.singles(tile, unnamed) {
            check_tile_component(state, counter, tile_index, component, served)?;
        }
        let Some(most) = self.most_subbands(tile, unnamed)? else {
            return Ok(());
        };
        if let Some(declaration) = &tile.qcd {
            return if declaration.subband_count() < most {
                Err(too_few_steps(declaration))
            } else {
                Ok(())
            };
        }
        let main = &state.main;
        let (short, under_qcd) = if let Unnamed::Alike(subbands) = unnamed {
            let mut steps = HeaderMap::default();
            let mut under_qcd = self.subbands.len() - main.qcc.len();
            for component in tile.named() {
                let declaration = main.quantization(component);
                add_one(&mut steps, declaration.subband_count())?;
                under_qcd -= usize::from(!main.qcc.overrides(component));
            }
            served.count(Some(subbands), tile.named())?;
            let least = first_left(self.by_steps.iter(), &steps);
            (
                least.is_some_and(|least| least < subbands),
                (under_qcd > 0).then_some(subbands),
            )
        } else {
            let mut named = HeaderMap::default();
            for component in self.part1_named(tile) {
                if !main.qcc.overrides(component) {
                    add_one(&mut named, self.subbands[usize::from(component)])?;
                }
            }
            served.count(None, tile.named())?;
            (
                self.short.iter().any(|component| !tile.names(*component)),
                first_left(self.by_subbands_under_qcd.iter().rev(), &named),
            )
        };
        if short {
            return Err(too_few_steps(&main.qcd));
        }
        if let Some(subbands) = under_qcd {
            served.raise(&main.qcd, subbands)?;
        }
        Ok(())
    }
}

/// Check that `component` of a tile has a step for each sub-band.
fn check_tile_component(
    state: &EffectiveHeaderState,
    counter: &Counter<'_>,
    tile_index: u16,
    component: u16,
    served: &mut Served,
) -> Result<()> {
    let mut style: CodingStyleMarker = state.coding_style(tile_index, component);
    let structure = counter.structure(Some(tile_index), Some(component));
    counter.apply(structure, &mut style)?;
    let subbands = counter.subbands(Some(tile_index), component, style)?;
    let declaration = state.quantization(tile_index, component);
    let derived = structure.is_some()
        && declaration.quantization.style == transform::QuantizationStyle::ScalarDerived;
    if !derived && declaration.subband_count() < subbands {
        return Err(too_few_steps(declaration));
    }
    served.raise(declaration, subbands)?;
    Ok(())
}

#[cfg(test)]
mod tests;
