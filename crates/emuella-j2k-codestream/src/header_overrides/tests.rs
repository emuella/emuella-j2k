//! Headers that give single components their own styles and quantisation, and
//! small headers of many tiles and components.

use super::super::part2::decomposition::Decompositions;
use super::super::part2_fixture::{ADS, COC, COD, DFS, QCC, QCD};
use super::super::{
    CodestreamError, CodestreamKind, Marker, MarkerSegment, SizMarker, parse, parse_siz,
    resolve_effective_header_state, retain_tile_part_header_markers,
};
use super::*;
use alloc::collections::BTreeMap;
use alloc::vec;

fn segment(bytes: &mut Vec<u8>, code: u16, payload: &[u8]) -> usize {
    let offset = bytes.len();
    bytes.extend(code.to_be_bytes());
    bytes.extend((payload.len() as u16 + 2).to_be_bytes());
    bytes.extend(payload);
    offset
}

/// SIZ of `tiles` columns and rows of tiles, each one sample in size.
fn image(rsiz: u16, components: u16, tiles: (u16, u16)) -> Vec<u8> {
    let mut siz = rsiz.to_be_bytes().to_vec();
    for value in [u32::from(tiles.0), u32::from(tiles.1), 0, 0, 1, 1, 0, 0] {
        siz.extend(value.to_be_bytes());
    }
    siz.extend(components.to_be_bytes());
    for _ in 0..components {
        siz.extend([7, 1, 1]);
    }
    let mut bytes = vec![0xff, 0x4f];
    segment(&mut bytes, 0xff51, &siz);
    bytes
}

/// A tile-part zero without packets, whose header `write` adds to.
fn tile_part(bytes: &mut Vec<u8>, tile: u16, write: impl FnOnce(&mut Vec<u8>)) {
    let start = bytes.len();
    let [high, low] = tile.to_be_bytes();
    segment(bytes, 0xff90, &[high, low, 0, 0, 0, 0, 0, 1]);
    write(bytes);
    bytes.extend([0xff, 0x93]);
    let length = (bytes.len() - start) as u32;
    bytes[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
}

fn cod(levels: u8) -> [u8; 10] {
    [0, 0, 0, 1, 0, levels, 4, 4, 0, 1]
}

fn coc(components: u16, component: u16, levels: u8) -> Vec<u8> {
    let mut payload = selector(components, component);
    payload.extend([0, levels, 4, 4, 0, 1]);
    payload
}

fn selector(components: u16, component: u16) -> Vec<u8> {
    let [high, low] = component.to_be_bytes();
    if components < 257 {
        vec![low]
    } else {
        vec![high, low]
    }
}

/// Exponents of `steps` sub-bands without quantisation.
fn exponents(steps: usize) -> Vec<u8> {
    let mut payload = vec![0x40];
    payload.resize(1 + steps, 72);
    payload
}

fn scan(bytes: &[u8]) -> Result<(SizMarker, Vec<MarkerSegment>)> {
    let mut markers = Vec::new();
    let mut offset = 2;
    // Every tile-part is without packets, so its header ends where it does.
    while bytes[offset..] != [0xff, 0xd9] {
        let code = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]);
        let length = u16::from_be_bytes([bytes[offset + 2], bytes[offset + 3]]);
        markers.push(MarkerSegment {
            marker: Marker::from_code(code),
            offset,
            data_offset: offset + 4,
            data_len: usize::from(length) - 2,
        });
        offset += 2 + usize::from(length);
        if code == 0xff90 {
            offset = retain_tile_part_header_markers(bytes, offset, &mut markers)?;
        }
    }
    let siz = parse_siz(&bytes[6..][..markers[0].data_len], 2)?;
    Ok((siz, markers))
}

fn resolve(bytes: &[u8]) -> Result<EffectiveHeaderState> {
    let (siz, markers) = scan(bytes)?;
    resolve_effective_header_state(bytes, &siz, CodestreamKind::J2k, &markers)
}

/// The work on a tile does not depend on how many components it leaves to the
/// main header. The tiles here have far more components together than their
/// headers have bytes.
#[test]
fn a_tile_costs_what_its_own_header_holds() {
    const COMPONENTS: u16 = 16_384;
    const TILES: (u16, u16) = (255, 80);
    let last = TILES.0 * TILES.1 - 1;
    #[derive(Clone, Copy)]
    struct Case {
        /// The styles of the main COD and of its COC for the first component
        /// and for each other. One with the high bit divides rows only.
        styles: (u8, Option<u8>, Option<u8>),
        /// The steps of the main QCD and of a QCC for each component.
        steps: (usize, Option<usize>),
        /// The style of each tile's COD and the steps of its QCD.
        tile: (Option<u8>, Option<usize>),
    }
    let case = |styles, steps, tile| Case {
        styles,
        steps,
        tile,
    };
    const ROWS: Option<u8> = Some(0x81);
    for case in [
        case((1, None, None), (4, None), (None, None)),
        case((1, Some(1), Some(1)), (4, Some(4)), (None, None)),
        case((1, Some(1), Some(1)), (4, Some(4)), (Some(0), None)),
        case((1, Some(1), Some(1)), (4, Some(4)), (None, Some(4))),
        case((1, ROWS, None), (4, None), (None, None)),
        case((1, ROWS, Some(1)), (4, Some(4)), (Some(0), Some(1))),
        case((1, ROWS, Some(1)), (4, Some(7)), (Some(2), None)),
        case((0x81, None, None), (2, None), (Some(0), None)),
        case((0x81, None, None), (2, None), (Some(0), Some(1))),
        case((0, ROWS, ROWS), (1, Some(2)), (Some(0), None)),
        case((0, ROWS, ROWS), (1, Some(4)), (Some(1), None)),
    ] {
        let (style, first, others) = case.styles;
        let part2 = style > 0x80 || first == ROWS;
        let mut bytes = image(if part2 { 0x8020 } else { 0 }, COMPONENTS, TILES);
        segment(&mut bytes, COD, &cod(style));
        segment(&mut bytes, QCD, &exponents(case.steps.0));
        if part2 {
            segment(&mut bytes, DFS, &[1, 1, 0x80]);
        }
        for component in 0..COMPONENTS {
            if let Some(levels) = if component == 0 { first } else { others } {
                segment(&mut bytes, COC, &coc(COMPONENTS, component, levels));
            }
            if let Some(steps) = case.steps.1 {
                // The first component has no use for more than its two.
                let steps = if case.tile == (Some(0), Some(1)) && component == 0 {
                    2
                } else {
                    steps
                };
                let mut qcc = selector(COMPONENTS, component);
                qcc.extend(exponents(steps));
                segment(&mut bytes, QCC, &qcc);
            }
        }
        for tile in 0..=last {
            tile_part(&mut bytes, tile, |bytes| {
                if let Some(levels) = case.tile.0 {
                    segment(bytes, COD, &cod(levels));
                }
                if let Some(steps) = case.tile.1 {
                    segment(bytes, QCD, &exponents(steps));
                }
                segment(bytes, COC, &coc(COMPONENTS, tile % COMPONENTS, 0));
            });
        }
        bytes.extend([0xff, 0xd9]);
        let state = resolve(&bytes).unwrap();
        assert_eq!(state.tiles.len(), usize::from(last) + 1);
        assert_eq!(state.coding_style(1, 1).decomposition_levels, 0);
        let inherited = case.tile.0.or(others).unwrap_or(style);
        let style = state.coding_style(last, COMPONENTS - 1);
        assert_eq!(style.decomposition_levels, inherited);
        let steps = case.tile.1.or(case.steps.1).unwrap_or(case.steps.0);
        let declaration = state.quantization(last, COMPONENTS - 1);
        assert_eq!(declaration.quantization.steps.len(), steps);
    }
}

/// What is kept of a derived declaration is the step that it signals, and each
/// tile-component gets the steps of its own sub-bands.
#[test]
fn a_derived_declaration_keeps_the_step_that_it_signals() {
    let derived = |exponent: u8| [0x41, exponent << 3, 0];
    let qcc = |component, exponent| {
        let mut payload = selector(3, component);
        payload.extend(derived(exponent));
        payload
    };
    // The 9-7 transform, which is what derived steps go with.
    let cod = |levels| {
        let mut payload = cod(levels);
        payload[9] = 0;
        payload
    };
    let mut bytes = image(0, 3, (2, 1));
    segment(&mut bytes, COD, &cod(1));
    segment(&mut bytes, QCD, &derived(9));
    segment(&mut bytes, QCC, &qcc(1, 10));
    tile_part(&mut bytes, 0, |bytes| {
        segment(bytes, COD, &cod(5));
        segment(bytes, QCC, &qcc(2, 11));
    });
    tile_part(&mut bytes, 1, |bytes| {
        segment(bytes, QCD, &derived(12));
    });
    bytes.extend([0xff, 0xd9]);
    let state = resolve(&bytes).unwrap();
    for (tile, levels, exponents) in [(0, 5, [9, 10, 11]), (1, 1, [12; 3])] {
        for (component, exponent) in (0..).zip(exponents) {
            let declaration = state.quantization(tile, component);
            let steps = &declaration.quantization.steps;
            assert_eq!((steps.len(), steps.capacity()), (1, 1));
            assert_eq!(steps[0].exponent, exponent);
            // Every level above the first two lowers the exponent by one.
            let subbands = 1 + 3 * usize::from(levels);
            assert!(declaration.subband_count() >= subbands);
            let finest = declaration
                .quantization
                .resolved_step(subbands - 1, None)
                .unwrap();
            assert_eq!(finest.exponent, i16::from(exponent + 1 - levels));
        }
    }
}

/// Small, repeatable choices.
struct Choices(u64);

impl Choices {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % count as u64) as usize
    }

    fn of(&mut self, values: &[u8]) -> u8 {
        values[self.below(values.len())]
    }
}

/// Steps of a declaration, and where its marker segment is.
#[derive(Clone, Copy)]
struct Steps {
    count: usize,
    derived: bool,
    serves: bool,
    offset: usize,
}

/// What one header gives, as it is written.
#[derive(Default)]
struct Scope {
    cod: Option<u8>,
    coc: BTreeMap<u16, u8>,
    qcd: Option<Steps>,
    qcc: BTreeMap<u16, Steps>,
}

impl Scope {
    fn style(&self, component: u16) -> Option<u8> {
        self.coc.get(&component).copied().or(self.cod)
    }

    fn steps(&self, component: u16) -> Option<Steps> {
        self.qcc.get(&component).copied().or(self.qcd)
    }
}

/// Sub-bands of a component with the main-header style `main` and, in a tile
/// that has one for it, `tile`, and whether they are those of Part 1. DFS 1
/// divides rows once, and DFS 2 both ways and then columns; ADS 3 goes one
/// sub-level deep and ADS 4 two.
fn subbands(main: u8, tile: Option<u8>) -> (usize, bool) {
    match (tile, main) {
        (None, 0x81) | (Some(0x83), 0x81) => (2, false),
        (None, 0x82) | (Some(0x83), 0x82) => (5, false),
        (Some(0x83), levels) => (1 + 3 * usize::from(levels), false),
        (Some(0x84), 0x81) => (5, false),
        (Some(0x84), 0x82) => (17, false),
        (Some(0x84), levels) => (1 + 12 * usize::from(levels), false),
        (Some(levels), _) | (None, levels) => (1 + 3 * usize::from(levels), true),
    }
}

/// Write a declaration of `subbands` steps, and return it.
fn declare(
    bytes: &mut Vec<u8>,
    component: Option<u8>,
    subbands: usize,
    more: usize,
    choices: &mut Choices,
) -> Steps {
    let derived = choices.below(6) == 0;
    let mut payload = component.into_iter().collect::<Vec<_>>();
    if derived {
        payload.extend([0x41, 72, 0]);
    } else {
        payload.extend(exponents(subbands + more));
    }
    let code = if component.is_some() { QCC } else { QCD };
    let offset = segment(bytes, code, &payload);
    Steps {
        // Two guard bits and LL exponent nine serve ten detail levels.
        count: if derived { 1 + 3 * 10 } else { subbands + more },
        derived,
        serves: more > 0 && !derived,
        offset,
    }
}

/// Each tile-component's style and steps are what a search of each header in
/// turn gives, and so is the first that is refused. A tile's COC comes before
/// its COD, and that before the main COC and COD (A.6.2), as QCC does before
/// QCD (A.6.5).
#[test]
fn styles_and_steps_are_those_of_a_search_for_each_component() {
    let mut choices = Choices(0x5eed);
    let (mut resolved, mut short, mut unused) = (0, 0, 0);
    for _ in 0..6_000 {
        let part2 = choices.below(2) == 1;
        let (main_styles, tile_styles) = if part2 {
            (&[0, 1, 2, 0x81, 0x82][..], &[0, 1, 3, 0x83, 0x84][..])
        } else {
            (&[0, 1, 2][..], &[0, 1, 2, 3][..])
        };
        let components = 1 + choices.below(5) as u16;
        let tiles = 1 + choices.below(4) as u16;
        let mut bytes = image(if part2 { 0x8020 } else { 0 }, components, (tiles, 1));
        let mut main = Scope {
            cod: Some(choices.of(main_styles)),
            ..Scope::default()
        };
        if part2 {
            // One of them at least is not a decomposition of Part 1.
            main.coc.insert(0, 0x81);
            segment(&mut bytes, DFS, &[1, 1, 0x80]);
            segment(&mut bytes, DFS, &[2, 2, 0x70]);
            segment(&mut bytes, ADS, &[3, 1, 0x40, 0]);
            segment(&mut bytes, ADS, &[4, 1, 0x80, 0]);
        }
        segment(&mut bytes, COD, &cod(main.cod.unwrap()));
        for component in 0..components {
            if !main.coc.contains_key(&component) && choices.below(3) == 0 {
                main.coc.insert(component, choices.of(main_styles));
            }
        }
        for (component, levels) in &main.coc {
            segment(&mut bytes, COC, &coc(components, *component, *levels));
        }
        let count = |main: &Scope, component| subbands(main.style(component).unwrap(), None).0;
        let more = |choices: &mut Choices| match choices.below(3) {
            0 if part2 => [3, 8, 12][choices.below(3)],
            _ => 0,
        };
        for component in (0..components).rev() {
            if choices.below(3) == 0 {
                let more = more(&mut choices);
                let count = count(&main, component);
                let name = Some(component as u8);
                let steps = declare(&mut bytes, name, count, more, &mut choices);
                main.qcc.insert(component, steps);
            }
        }
        let most = (0..components)
            .filter(|component| !main.qcc.contains_key(component))
            .map(|component| count(&main, component))
            .max()
            .unwrap_or(subbands(main.cod.unwrap(), None).0);
        let extra = more(&mut choices);
        main.qcd = Some(declare(&mut bytes, None, most, extra, &mut choices));

        let mut scopes = Vec::new();
        // The tiles come in descending order, which decides what fails first.
        for tile in (0..tiles).rev() {
            let mut own = Scope::default();
            tile_part(&mut bytes, tile, |bytes| {
                if choices.below(3) == 0 {
                    own.cod = Some(choices.of(tile_styles));
                    segment(bytes, COD, &cod(own.cod.unwrap()));
                }
                for component in 0..components {
                    if choices.below(4) == 0 {
                        let levels = choices.of(tile_styles);
                        own.coc.insert(component, levels);
                        segment(bytes, COC, &coc(components, component, levels));
                    }
                }
                let count = |own: &Scope, component| {
                    subbands(main.style(component).unwrap(), own.style(component)).0
                };
                for component in 0..components {
                    if choices.below(4) == 0 {
                        let count = count(&own, component);
                        let name = Some(component as u8);
                        let steps = declare(bytes, name, count, 0, &mut choices);
                        own.qcc.insert(component, steps);
                    }
                }
                if choices.below(3) == 0 {
                    let most = (0..components)
                        .filter(|component| !own.qcc.contains_key(component))
                        .map(|component| count(&own, component))
                        .max()
                        .unwrap_or_else(|| subbands(main.cod.unwrap(), own.cod).0);
                    own.qcd = Some(declare(bytes, None, most, 0, &mut choices));
                }
            });
            scopes.push((tile, own));
        }
        bytes.extend([0xff, 0xd9]);

        let mut most = BTreeMap::new();
        let mut refused = None;
        for (_, own) in &scopes {
            for component in 0..components {
                let (count, part1) = subbands(main.style(component).unwrap(), own.style(component));
                let steps = own.steps(component).or(main.steps(component)).unwrap();
                if steps.count < count && (part1 || !steps.derived) {
                    refused = refused.or(Some(steps.offset));
                }
                let most = most.entry(steps.offset).or_insert(0);
                *most = count.max(*most);
            }
        }
        let too_few = refused.is_some();
        for steps in main.qcc.values().rev().chain(&main.qcd) {
            if steps.serves && most.get(&steps.offset) != Some(&steps.count) {
                refused = refused.or(Some(steps.offset));
            }
        }

        let result = resolve(&bytes);
        let Some(offset) = refused else {
            resolved += 1;
            let state = result.unwrap();
            for (tile, own) in &scopes {
                for component in 0..components {
                    let steps = own.steps(component).or(main.steps(component)).unwrap();
                    let declaration = state.quantization(*tile, component);
                    assert_eq!(declaration.marker_offset, steps.offset);
                    let expected = own.style(component).or(main.style(component)).unwrap();
                    if expected < 0x80 {
                        let style = state.coding_style(*tile, component);
                        assert_eq!(style.decomposition_levels, expected);
                    }
                }
            }
            continue;
        };
        let message = if too_few {
            short += 1;
            "effective quantization declaration does not provide every tile-component subband"
        } else {
            unused += 1;
            "a quantization declaration has more steps than any tile-component has subbands"
        };
        let expected = |error: &CodestreamError| match error {
            CodestreamError::InvalidMarker {
                offset: found,
                message: text,
                ..
            } => *found == Some(offset) && *text == message,
            _ => false,
        };
        assert!(result.as_ref().is_err_and(expected), "{offset}: {result:?}");
    }
    assert!(
        resolved > 1_000 && short > 500 && unused > 500,
        "{resolved} {short} {unused}"
    );
}

/// The sub-bands of a component that a tile does not name count towards the
/// bound when it has an arbitrary decomposition there. A tile's COD can give
/// one to each component, or take it from those that have one.
#[test]
fn components_that_a_tile_looks_at_singly_are_bounded() {
    // The first component divides rows only.
    let mut main = image(0x8020, 4, (1, 1));
    segment(&mut main, COD, &cod(0));
    segment(&mut main, DFS, &[1, 1, 0x80]);
    segment(&mut main, ADS, &[2, 1, 0x40, 0]);
    segment(&mut main, COC, &coc(4, 0, 0x81));
    segment(&mut main, COC, &coc(4, 1, 1));
    segment(&mut main, QCD, &exponents(4));
    for component in 2..4 {
        let qcc = [&[component][..], &exponents(4)].concat();
        segment(&mut main, QCC, &qcc);
    }
    for (tile_style, subbands) in [(None, 2), (Some(0x82), 2 + 4), (Some(1), 0)] {
        let mut bytes = main.clone();
        tile_part(&mut bytes, 0, |bytes| {
            if let Some(style) = tile_style {
                segment(bytes, COD, &cod(style));
            }
            segment(bytes, COC, &coc(4, 2, 1));
            segment(bytes, COC, &coc(4, 3, 1));
        });
        bytes.extend([0xff, 0xd9]);
        let state = resolve(&bytes).unwrap();

        let (siz, markers) = scan(&bytes).unwrap();
        let decompositions = Decompositions::resolve(&bytes, &siz, &markers).unwrap();
        let counter = Counter::new(decompositions.as_ref());
        let inherited = InheritedComponents::new(&state.main, &counter, vec![2, 4, 1, 1]).unwrap();
        let check = |left| {
            counter.restore(left);
            inherited.check_tile(&state, &counter, 0, &mut Served::default())
        };
        assert!(check(subbands).is_ok());
        let bounded = |result| {
            let Err(CodestreamError::Unsupported { message, .. }) = result else {
                return false;
            };
            message == "the arbitrary decompositions of a codestream are bounded to 32 Mi sub-bands"
        };
        assert!((0..subbands).all(|left| bounded(check(left))));
    }
}

/// A tile has one first tile-part, so that its overrides are read once. The
/// second is within the header of the first, where only the resolver sees it.
#[test]
fn a_second_first_tile_part_is_refused() {
    let mut bytes = image(0, 2, (1, 1));
    segment(&mut bytes, COD, &cod(0));
    segment(&mut bytes, QCD, &exponents(1));
    let mut second = 0;
    tile_part(&mut bytes, 0, |bytes| {
        second = segment(bytes, 0xff90, &[0, 0, 0, 0, 0, 0, 0, 1]);
        segment(bytes, COC, &coc(2, 1, 0));
    });
    bytes.extend([0xff, 0xd9]);
    assert!(matches!(
        parse(&bytes),
        Err(CodestreamError::InvalidMarker { offset: Some(offset), marker: Some(Marker::Sot), .. })
            if offset == second
    ));
}

/// All styles together are those of a search for each component, which takes
/// the first of a list that a caller has repeated.
#[test]
fn the_main_styles_of_all_components_are_those_of_each() {
    const COMPONENTS: u16 = 300;
    let mut bytes = image(0, COMPONENTS, (1, 1));
    segment(&mut bytes, COD, &cod(1));
    segment(&mut bytes, QCD, &exponents(7));
    for component in (0..COMPONENTS).rev().step_by(3) {
        let levels = (component % 2) as u8 * 2;
        segment(&mut bytes, COC, &coc(COMPONENTS, component, levels));
    }
    tile_part(&mut bytes, 0, |_| ());
    bytes.extend([0xff, 0xd9]);
    let mut codestream = parse(&bytes).unwrap();
    assert_eq!(codestream.uniform_effective_coding_style(), None);

    let mut again = codestream.component_coding_styles[0];
    again.coding_style.decomposition_levels = 5;
    codestream.component_coding_styles.push(again);
    let styles = codestream.effective_coding_styles().unwrap();
    assert_eq!(styles.len(), usize::from(COMPONENTS));
    for (component, style) in (0..).zip(&styles) {
        assert_eq!(codestream.effective_coding_style(component), Some(*style));
    }

    // Overrides that say what COD does leave the style uniform.
    let style = codestream.coding_style.unwrap();
    for coc in &mut codestream.component_coding_styles {
        coc.coding_style = style;
    }
    codestream
        .component_coding_styles
        .last_mut()
        .unwrap()
        .coding_style
        .decomposition_levels = 5;
    assert_eq!(codestream.uniform_effective_coding_style(), Some(style));
    assert_eq!(
        codestream.try_effective_coding_styles().unwrap(),
        codestream.effective_coding_styles()
    );

    codestream.coding_style = None;
    assert_eq!(codestream.effective_coding_styles(), None);
    assert_eq!(codestream.uniform_effective_coding_style(), None);
}
