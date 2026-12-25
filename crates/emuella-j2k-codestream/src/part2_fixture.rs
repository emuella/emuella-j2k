//! Hand-built codestream headers for the ISO/IEC 15444-2 signalling tests.
//!
//! Every value is written from Annex A of that part. The tile-parts hold one
//! empty packet, so that nothing here is decodable image data.
//! The functions that start with `with` add extensions to a codestream that
//! holds some.

use alloc::vec;
use alloc::vec::Vec;

use super::part2::Part2Extension;

/// A marker code and its segment's payload, without the length field.
pub type Segment = (u16, Vec<u8>);

pub const CAP: u16 = 0xff50;
pub const COD: u16 = 0xff52;
pub const COC: u16 = 0xff53;
pub const QPD: u16 = 0xff5a;
pub const QPC: u16 = 0xff5b;
pub const QCD: u16 = 0xff5c;
pub const QCC: u16 = 0xff5d;
pub const RGN: u16 = 0xff5e;
pub const POC: u16 = 0xff5f;
pub const PPT: u16 = 0xff61;
pub const DCO: u16 = 0xff70;
pub const VMS: u16 = 0xff71;
pub const DFS: u16 = 0xff72;
pub const ADS: u16 = 0xff73;
pub const MCT: u16 = 0xff74;
pub const MCC: u16 = 0xff75;
pub const NLT: u16 = 0xff76;
pub const MCO: u16 = 0xff77;
pub const CBD: u16 = 0xff78;
pub const ATK: u16 = 0xff79;
pub const RLT: u16 = 0xff95;

/// The headers of an 8 × 8, one-tile codestream.
#[derive(Debug, Clone)]
pub struct Headers {
    pub rsiz: u16,
    /// Ssiz of each component.
    pub components: Vec<u8>,
    /// Main header segments after SIZ, before the default COD and QCD.
    pub main: Vec<Segment>,
    /// The segments of each tile-part header.
    pub tile_parts: Vec<Vec<Segment>>,
}

impl Headers {
    #[must_use]
    pub fn new(rsiz: u16) -> Self {
        Self {
            rsiz,
            components: vec![7; 3],
            main: Vec::new(),
            tile_parts: vec![Vec::new()],
        }
    }

    #[must_use]
    pub fn main(mut self, code: u16, payload: impl Into<Vec<u8>>) -> Self {
        self.main.push((code, payload.into()));
        self
    }

    /// Add a segment to the first tile-part header.
    #[must_use]
    pub fn tile(mut self, code: u16, payload: impl Into<Vec<u8>>) -> Self {
        self.tile_parts[0].push((code, payload.into()));
        self
    }

    #[must_use]
    pub fn components(mut self, depths: &[u8]) -> Self {
        self.components = depths.to_vec();
        self
    }

    /// Serialise, adding a one-level COD and QCD where `main` has none.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut siz = self.rsiz.to_be_bytes().to_vec();
        for value in [8_u32, 8, 0, 0, 8, 8, 0, 0] {
            siz.extend(value.to_be_bytes());
        }
        siz.extend((self.components.len() as u16).to_be_bytes());
        for depth in &self.components {
            siz.extend([*depth, 1, 1]);
        }
        let mut bytes = vec![0xff, 0x4f];
        push(&mut bytes, 0xff51, &siz);
        for (code, payload) in &self.main {
            push(&mut bytes, *code, payload);
        }
        if !self.main.iter().any(|(code, _)| *code == COD) {
            push(&mut bytes, COD, &cod(0, 0, 0, 1, 1));
        }
        if !self.main.iter().any(|(code, _)| *code == QCD) {
            push(&mut bytes, QCD, &[0x40, 64, 72, 72, 80]);
        }
        for (part, segments) in self.tile_parts.iter().enumerate() {
            let start = bytes.len();
            let mut sot = vec![0; 6];
            if self.rsiz & 0x8800 == 0x8800 {
                sot.extend((part as u16).to_be_bytes());
                sot.extend((self.tile_parts.len() as u16).to_be_bytes());
            } else {
                sot.extend([part as u8, self.tile_parts.len() as u8]);
            }
            push(&mut bytes, 0xff90, &sot);
            for (code, payload) in segments {
                push(&mut bytes, *code, payload);
            }
            bytes.extend([0xff, 0x93, 0]);
            let length = (bytes.len() - start) as u32;
            bytes[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
        }
        bytes.extend([0xff, 0xd9]);
        bytes
    }
}

fn push(bytes: &mut Vec<u8>, code: u16, payload: &[u8]) {
    bytes.extend(code.to_be_bytes());
    bytes.extend((payload.len() as u16 + 2).to_be_bytes());
    bytes.extend(payload);
}

/// A COD payload with one layer and 64 × 64 code-blocks.
#[must_use]
pub fn cod(style: u8, progression: u8, transform: u8, decomposition: u8, wavelet: u8) -> Vec<u8> {
    vec![
        style,
        progression,
        0,
        1,
        transform,
        decomposition,
        4,
        4,
        0,
        wavelet,
    ]
}

/// `payload` followed by `tail`.
#[must_use]
pub fn join(payload: &[u8], tail: &[u8]) -> Vec<u8> {
    [payload, tail].concat()
}

/// A gamma NLT payload for all components with 12-bit unsigned output.
#[must_use]
pub fn gamma_nlt() -> Vec<u8> {
    vec![
        0xff, 0xff, 11, 1, 0, 0x80, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
    ]
}

/// Two codestream components decorrelated into four reconstructed ones, with
/// an offset for each.
#[must_use]
pub fn component_transform() -> Headers {
    let matrix: Vec<u8> = [1.0_f32, 0.0, 0.0, 1.0, 0.5, 0.5, -1.0, 1.0]
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    let offsets: Vec<u8> = [0_i16, 0, 512, -512]
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect();
    Headers::new(0x8100)
        .components(&[0x88, 0x88])
        .main(COD, cod(0, 0, 2, 1, 0))
        .main(MCO, [1, 5])
        .main(CBD, [0x80, 4, 9])
        .main(
            MCC,
            [
                0, 0, 5, 0, 0, 0, 1, 1, 0, 2, 0, 1, 0, 4, 0, 1, 2, 3, 0, 2, 7,
            ],
        )
        .main(MCT, join(&[0, 0, 0x02, 2, 0, 0], &offsets))
        .main(MCT, join(&[0, 0, 0x09, 7, 0, 0], &matrix))
}

/// A CBD payload that gives each image component its bit depth and sign.
#[must_use]
pub fn cbd(depths: &[(u8, bool)]) -> Vec<u8> {
    let mut payload = (depths.len() as u16).to_be_bytes().to_vec();
    payload.extend(
        depths
            .iter()
            .map(|(bits, signed)| (bits - 1) | (u8::from(*signed) << 7)),
    );
    payload
}

/// The elements of an MCT array.
#[derive(Debug, Clone, Copy)]
pub enum Elements<'a> {
    I16(&'a [i16]),
    I32(&'a [i32]),
    F32(&'a [f32]),
    F64(&'a [f64]),
}

/// The array types of Table A.32.
pub const DEPENDENCY: u8 = 0;
pub const DECORRELATION: u8 = 1;
pub const OFFSET: u8 = 2;

/// The type of a wavelet-based collection, beside the array types that name
/// the others.
pub const WAVELET: u8 = 3;

/// An MCT payload that holds the whole array `index` of type `kind`.
#[must_use]
pub fn mct(kind: u8, index: u8, elements: Elements<'_>) -> Vec<u8> {
    let (element_type, bytes): (u8, Vec<u8>) = match elements {
        Elements::I16(values) => (0, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
        Elements::I32(values) => (1, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
        Elements::F32(values) => (2, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
        Elements::F64(values) => (3, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
    };
    join(&[0, 0, element_type << 2 | kind, index, 0, 0], &bytes)
}

/// One component collection of an MCC payload.
#[derive(Debug, Clone, Copy)]
pub struct Collection<'a> {
    /// [`DEPENDENCY`], [`DECORRELATION`] or [`WAVELET`].
    pub kind: u8,
    pub inputs: &'a [u16],
    pub outputs: &'a [u16],
    pub reversible: bool,
    /// The transformation and offset arrays, or zero for none. A
    /// [`WAVELET`] collection names its kernel in place of the first.
    pub array: u8,
    pub offsets: u8,
    /// The decomposition levels and Omcc of a [`WAVELET`] collection.
    pub levels: u8,
    pub origin: u32,
}

impl<'a> Collection<'a> {
    /// A null transformation that moves `inputs` to `outputs`.
    #[must_use]
    pub fn null(inputs: &'a [u16], outputs: &'a [u16]) -> Self {
        Self {
            kind: DECORRELATION,
            inputs,
            outputs,
            reversible: false,
            array: 0,
            offsets: 0,
            levels: 0,
            origin: 0,
        }
    }

    /// The same collection with a dependency array in place of a
    /// decorrelation array.
    #[must_use]
    pub fn dependency(self) -> Self {
        Self {
            kind: DEPENDENCY,
            ..self
        }
    }

    /// A wavelet-based transform over `components` with a kernel that Table
    /// A.20 numbers, or that ATK defines.
    #[must_use]
    pub fn wavelet(components: &'a [u16], kernel: u8, levels: u8, origin: u32) -> Self {
        Self {
            kind: WAVELET,
            array: kernel,
            levels,
            origin,
            ..Self::null(components, components)
        }
    }

    #[must_use]
    pub fn irreversible(inputs: &'a [u16], outputs: &'a [u16], array: u8, offsets: u8) -> Self {
        Self {
            array,
            offsets,
            ..Self::null(inputs, outputs)
        }
    }

    #[must_use]
    pub fn reversible(inputs: &'a [u16], outputs: &'a [u16], array: u8, offsets: u8) -> Self {
        Self {
            reversible: true,
            ..Self::irreversible(inputs, outputs, array, offsets)
        }
    }
}

/// An MCC payload that defines transformation stage `index`.
#[must_use]
pub fn mcc(index: u8, collections: &[Collection<'_>]) -> Vec<u8> {
    let mut payload = vec![0, 0, index, 0, 0];
    payload.extend((collections.len() as u16).to_be_bytes());
    for collection in collections {
        payload.push(collection.kind);
        for list in [collection.inputs, collection.outputs] {
            payload.extend((list.len() as u16 | 0x8000).to_be_bytes());
            payload.extend(list.iter().flat_map(|index| index.to_be_bytes()));
        }
        let wavelet = collection.kind == WAVELET;
        payload.extend([
            if wavelet {
                collection.levels
            } else {
                u8::from(collection.reversible)
            },
            collection.offsets,
            collection.array,
        ]);
        if wavelet {
            payload.extend(collection.origin.to_be_bytes());
        }
    }
    payload
}

/// An MCO payload that applies `stages` in order.
#[must_use]
pub fn mco(stages: &[u8]) -> Vec<u8> {
    join(&[stages.len() as u8], stages)
}

/// Turn a Part 1 codestream without a component transform into one that uses
/// array-based ones: declare them in Rsiz, select them in the main COD, and
/// add `main` to the main header and each entry of `tiles` to the first
/// tile-part header of its tile.
///
/// # Panics
///
/// Panics when `bytes` is not a codestream whose tile-parts state their
/// lengths.
#[must_use]
pub fn with_component_transforms(
    bytes: &[u8],
    main: &[Segment],
    tiles: &[(u16, Vec<Segment>)],
) -> Vec<u8> {
    with_selected_component_transforms(bytes, 2, main, tiles)
}

/// [`with_component_transforms`] where the main COD holds `selected` for the
/// kinds of transform in use (Table A.8): 2 for array-based ones, 4 for
/// wavelet-based ones, and 6 for both.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_selected_component_transforms(
    bytes: &[u8],
    selected: u8,
    main: &[Segment],
    tiles: &[(u16, Vec<Segment>)],
) -> Vec<u8> {
    let mut output = with_segments(bytes, 0x8100, main, tiles);
    let mut at = 2;
    while output[at..at + 2] != COD.to_be_bytes() {
        at += 2 + usize::from(u16::from_be_bytes([output[at + 2], output[at + 3]]));
    }
    output[at + 8] = selected;
    output
}

/// Turn the Part 1 codestream `bytes`, or one with component transforms, into
/// one that declares non-linear point transformations, and add the segments
/// of `main` and `tiles` as [`with_component_transforms`] does.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_point_transforms(
    bytes: &[u8],
    main: &[Segment],
    tiles: &[(u16, Vec<Segment>)],
) -> Vec<u8> {
    with_segments(bytes, 0x8200, main, tiles)
}

/// Declare variable DC offsets in a codestream without component transforms
/// of Part 2, and add the segments of `main` and `tiles` as
/// [`with_component_transforms`] does.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_dc_offsets(bytes: &[u8], main: &[Segment], tiles: &[(u16, Vec<Segment>)]) -> Vec<u8> {
    with_segments(bytes, 0x8001, main, tiles)
}

/// Declare visual masking in a codestream without component transforms of
/// Part 2, and add the segments of `main` and `tiles` as
/// [`with_component_transforms`] does.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_visual_masking(
    bytes: &[u8],
    main: &[Segment],
    tiles: &[(u16, Vec<Segment>)],
) -> Vec<u8> {
    with_segments(bytes, 0x8008, main, tiles)
}

/// The offsets of a DCO segment (Table A.21).
#[derive(Debug, Clone, Copy)]
pub enum Offsets<'a> {
    U8(&'a [u8]),
    I16(&'a [i16]),
    F32(&'a [f32]),
    F64(&'a [f64]),
}

/// A DCO segment with an offset for each component.
#[must_use]
pub fn dco(offsets: Offsets<'_>) -> Segment {
    let (kind, bytes): (u8, Vec<u8>) = match offsets {
        Offsets::U8(values) => (0, values.to_vec()),
        Offsets::I16(values) => (1, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
        Offsets::F32(values) => (2, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
        Offsets::F64(values) => (3, values.iter().flat_map(|v| v.to_be_bytes()).collect()),
    };
    (DCO, join(&[kind], &bytes))
}

/// Declare variable scalar quantisation and replace the payload of the QCD
/// segment in the main header.
///
/// # Panics
///
/// Panics when `bytes` has no such segment.
#[must_use]
pub fn with_quantisation(bytes: &[u8], payload: &[u8]) -> Vec<u8> {
    let trellis = payload.first().is_some_and(|style| style & 0x1f > 5);
    let mut output = with_segments(bytes, if trellis { 0x8004 } else { 0x8002 }, &[], &[]);
    let mut at = 2;
    while output[at..at + 2] != QCD.to_be_bytes() {
        assert_ne!(output[at..at + 2], [0xff, 0x90]);
        at += 2 + usize::from(u16::from_be_bytes([output[at + 2], output[at + 3]]));
    }
    let end = at + 2 + usize::from(u16::from_be_bytes([output[at + 2], output[at + 3]]));
    let mut segment = Vec::new();
    push(&mut segment, QCD, payload);
    output.splice(at..end, segment);
    output
}

/// Give a codestream of `layers` layers, whose tile-part headers hold PLT and
/// whose packets are ordered by precinct, the RLT segments that its packets
/// need: an index, then lengths of 32 bits when `wide` and 16 bits otherwise.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_precinct_lengths(bytes: &[u8], layers: usize, wide: bool) -> Vec<u8> {
    let mut tiles = Vec::new();
    let mut at = bytes
        .windows(2)
        .position(|marker| marker == [0xff, 0x90])
        .unwrap();
    while bytes[at..at + 2] == [0xff, 0x90] {
        let length = u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap()) as usize;
        let plt = bytes[at..at + length]
            .windows(2)
            .position(|marker| marker == [0xff, 0x58])
            .unwrap()
            + at;
        let end = plt + 2 + usize::from(u16::from_be_bytes([bytes[plt + 2], bytes[plt + 3]]));
        let mut packets = vec![0_u32];
        for byte in &bytes[plt + 5..end] {
            let packet = packets.last_mut().unwrap();
            *packet = *packet << 7 | u32::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                packets.push(0);
            }
        }
        packets.pop();
        let precincts = packets
            .chunks(layers)
            .map(|packets| packets.iter().sum())
            .collect::<Vec<u32>>();
        let lengths = rlt(&precincts, wide);
        let descriptor = (precincts.len() as u16) << 1 | u16::from(wide);
        let index = join(
            &(lengths.1.len() as u32 + 4).to_be_bytes(),
            &descriptor.to_be_bytes(),
        );
        let tile = u16::from_be_bytes([bytes[at + 4], bytes[at + 5]]);
        assert_eq!(bytes[at + 10], 0, "one tile-part for each tile");
        tiles.push((tile, vec![(RLT, index), lengths]));
        at += length;
    }
    with_segments(bytes, 0x8000, &[], &tiles)
}

/// Split each tile-part of what [`with_precinct_lengths`] gives in two, each of
/// which holds the lengths of its own precincts, the first after an index.
///
/// # Panics
///
/// Panics as [`with_component_transforms`] does.
#[must_use]
pub fn with_precinct_lengths_in_tile_parts(bytes: &[u8], layers: usize) -> Vec<u8> {
    let bytes = with_precinct_lengths(bytes, layers, true);
    let word = |at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]);
    let after = |at: usize| at + 2 + usize::from(word(at + 2));
    let mut at = 2;
    while word(at) != 0xff90 {
        at = after(at);
    }
    let mut output = bytes[..at].to_vec();
    while word(at) == 0xff90 {
        let end = at + u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap()) as usize;
        let mut header = Vec::new();
        let mut lengths = Vec::new();
        let mut segment = at + 12;
        while word(segment) != 0xff93 {
            let next = after(segment);
            match word(segment) {
                // The last of them has the lengths.
                RLT => {
                    lengths = bytes[segment + 8..next]
                        .as_chunks()
                        .0
                        .iter()
                        .map(|length| u32::from_be_bytes(*length))
                        .collect();
                }
                // PLT would have to be split as well.
                0xff58 => {}
                _ => header.extend(&bytes[segment..next]),
            }
            segment = next;
        }
        let (first, second) = lengths.split_at(lengths.len() / 2);
        let start = segment + 2;
        let middle = start + first.iter().sum::<u32>() as usize;
        let run = rlt(first, true);
        let index = join(
            &(run.1.len() as u32 + 4).to_be_bytes(),
            &((first.len() as u16) << 1 | 1).to_be_bytes(),
        );
        for (part, segments, packets) in [
            (0, vec![(RLT, index), run], start..middle),
            (1, vec![rlt(second, true)], middle..end),
        ] {
            let sot = output.len();
            output.extend(&bytes[at..at + 10]);
            output.extend([part, 2]);
            if part == 0 {
                output.extend(&header);
            }
            for (code, payload) in &segments {
                push(&mut output, *code, payload);
            }
            output.extend([0xff, 0x93]);
            output.extend(&bytes[packets]);
            let length = (output.len() - sot) as u32;
            output[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
        }
        at = end;
    }
    output.extend(&bytes[at..]);
    output
}

/// An RLT segment with precinct lengths of 32 or 16 bits.
#[must_use]
pub fn rlt(lengths: &[u32], wide: bool) -> Segment {
    let mut payload = (0x8000_0000 | u32::from(wide)).to_be_bytes().to_vec();
    for length in lengths {
        payload.extend(&length.to_be_bytes()[if wide { 0 } else { 2 }..]);
    }
    (RLT, payload)
}

/// The transformation of an NLT marker segment (Table A.44).
#[derive(Debug, Clone, Copy)]
pub enum NonLinearity<'a> {
    None,
    /// E, S, T, A and B, each with 16 fraction bits.
    Gamma([u32; 5]),
    /// Dmin, Dmax, PTval and the table values.
    LookUpTable(u32, u32, u8, &'a [u32]),
    SignMagnitude,
}

/// An NLT segment for `component`, or for all components, whose output has
/// `bits` bits and may be signed.
#[must_use]
pub fn nlt(
    component: Option<u16>,
    (bits, signed): (u8, bool),
    transform: NonLinearity<'_>,
) -> Segment {
    let mut payload = component.unwrap_or(0xffff).to_be_bytes().to_vec();
    payload.push((bits - 1) | (u8::from(signed) << 7));
    match transform {
        NonLinearity::None => payload.push(0),
        NonLinearity::Gamma(parameters) => {
            payload.push(1);
            for parameter in parameters {
                payload.extend(&parameter.to_be_bytes()[1..]);
            }
        }
        NonLinearity::LookUpTable(minimum, maximum, precision, values) => {
            payload.push(2);
            payload.extend((values.len() as u16 - 1).to_be_bytes());
            payload.extend(minimum.to_be_bytes());
            payload.extend(maximum.to_be_bytes());
            payload.push(precision);
            let bytes = match precision {
                ..=8 => 1,
                9..=16 => 2,
                _ => 4,
            };
            for value in values {
                payload.extend(&value.to_be_bytes()[4 - bytes..]);
            }
        }
        NonLinearity::SignMagnitude => payload.push(3),
    }
    (NLT, payload)
}

/// Set the bits of `capabilities` in Rsiz and add `main` to
/// the main header and each entry of `tiles` to the first tile-part header of
/// its tile.
fn with_segments(
    bytes: &[u8],
    capabilities: u16,
    main: &[Segment],
    tiles: &[(u16, Vec<Segment>)],
) -> Vec<u8> {
    let word = |at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]);
    let mut output = bytes[..2].to_vec();
    let mut at = 2;
    while word(at) != 0xff90 {
        let end = at + 2 + usize::from(word(at + 2));
        let start = output.len();
        output.extend(&bytes[at..end]);
        if word(at) == 0xff51 {
            let rsiz = word(at + 4) | capabilities;
            output[start + 4..start + 6].copy_from_slice(&rsiz.to_be_bytes());
        }
        at = end;
    }
    for (code, payload) in main {
        push(&mut output, *code, payload);
    }
    while word(at) == 0xff90 {
        let end = at + u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap()) as usize;
        let start = output.len();
        output.extend(&bytes[at..at + 12]);
        for (_, segments) in tiles
            .iter()
            .filter(|(tile, _)| *tile == word(at + 4) && bytes[at + 10] == 0)
        {
            for (code, payload) in segments {
                push(&mut output, *code, payload);
            }
        }
        output.extend(&bytes[at + 12..end]);
        let length = (output.len() - start) as u32;
        output[start + 6..start + 10].copy_from_slice(&length.to_be_bytes());
        at = end;
    }
    output.extend(&bytes[at..]);
    output
}

/// An ATK payload: kernel `index`, reversible with two lifting steps of this
/// project's own. The factors of the first add up to -1, which makes the gain of
/// the low-pass filter 1.
#[must_use]
pub fn kernel(index: u8, whole_sample_symmetric: bool) -> Vec<u8> {
    if whole_sample_symmetric {
        vec![0x58, index, 2, 3, 4, 2, 0xfb, 1, 4, 5, 1, 3]
    } else {
        vec![0x50, index, 2, 0xff, 2, 1, 2, 0xfd, 0xff, 0, 3, 4, 2, 1, 2]
    }
}

/// One codestream for each extension that the headers can signal, which uses
/// that extension alone.
#[must_use]
pub fn extension_streams() -> Vec<(Part2Extension, Headers)> {
    use Part2Extension as Extension;

    let plain = || Headers::new(0x8000);
    let ccap2 =
        |value: u16| Headers::new(0xc000).main(CAP, join(&[0x40, 0, 0, 0], &value.to_be_bytes()));
    vec![
        (Extension::MultipleComponentTransform, component_transform()),
        (
            Extension::NonLinearPointTransform,
            Headers::new(0x8200).main(NLT, gamma_nlt()),
        ),
        (
            Extension::VariableDcOffset,
            Headers::new(0x8001).main(DCO, [1, 0, 5, 0xff, 0xfb, 0, 0]),
        ),
        (
            Extension::VariableScalarQuantisation,
            Headers::new(0x8002)
                .main(COD, cod(0, 0, 0, 1, 0))
                .main(QCD, [0x43, 0xff, 0x9c, 0x48, 0x01]),
        ),
        (
            Extension::TrellisCodedQuantisation,
            Headers::new(0x8004)
                .main(COD, cod(0, 0, 0, 1, 0))
                .main(QCD, [0x49, 0x48, 0x01]),
        ),
        (
            Extension::VisualMasking,
            Headers::new(0x8008)
                .main(COD, cod(0, 0, 0, 1, 0))
                .main(QCD, [0x41, 0x48, 0x01])
                .main(VMS, [0xff, 0xff, 0x81, 4, 2, 90, 64]),
        ),
        (
            Extension::ArbitraryDecomposition,
            Headers::new(0x8020)
                .main(COD, cod(0, 0, 0, 0x81, 1))
                .main(DFS, [1, 1, 0x40]),
        ),
        (
            Extension::WholeSampleSymmetricKernel,
            Headers::new(0x8080)
                .main(COD, cod(0, 0, 0, 1, 2))
                .main(ATK, kernel(2, true)),
        ),
        (
            Extension::ArbitraryKernel,
            Headers::new(0x8040)
                .main(COD, cod(0, 0, 0, 1, 2))
                .main(ATK, kernel(2, false)),
        ),
        (
            Extension::SingleSampleOverlap,
            Headers::new(0x8010).main(COD, join(&cod(0, 0, 0, 1, 1), &[0xc8, 0])),
        ),
        (
            Extension::CodeBlockAnchor,
            plain().main(COD, cod(0x08, 0, 0, 1, 1)),
        ),
        (
            Extension::ArbitraryRegionOfInterest,
            Headers::new(0x8400).main(
                RGN,
                [1, 1, 9, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0, 6],
            ),
        ),
        (
            Extension::PrecinctDependentQuantisation,
            Headers::new(0x8800).tile(QPD, [1, 0, 0x40, 72, 72, 80]),
        ),
        (
            Extension::BlockCoderExtensions,
            ccap2(0x8000).main(COD, join(&cod(0x20, 0, 0, 1, 1), &[0, 2])),
        ),
        (
            Extension::PrclProgression,
            ccap2(0x4000).main(COD, cod(0, 5, 0, 1, 1)),
        ),
        (
            Extension::PrecinctLengths,
            plain()
                .main(COD, cod(0, 2, 0, 1, 1))
                .tile(RLT, [0x80, 0, 0, 0, 0, 1, 0, 0]),
        ),
        (Extension::ReservedCapability, Headers::new(0x9000)),
    ]
}
