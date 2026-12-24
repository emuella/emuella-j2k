//! Arbitrary decompositions and whole-sample symmetric kernels of ISO/IEC
//! 15444-2, through the public decoder.
//!
//! The strings that describe a decomposition, its sub-bands and the synthesis
//! are written anew here, from F.2.3 to F.2.5 (PDF pages 74 to 82) and G.2 and
//! G.3 (pages 96 to 100), so that a mistake common to both coders shows.
//! Marker segments and single values worked by hand are in the encoder's own
//! tests.

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeControl, GeneralEncodeDcOffsets as Offsets, GeneralEncodeDeadzone as Deadzone,
    GeneralEncodeDecomposition as Decomposition, GeneralEncodeError as Error,
    GeneralEncodeIrreversibleKernel as Irreversible, GeneralEncodeKernel as Kernel,
    GeneralEncodeLayers, GeneralEncodePart2 as Part2, GeneralEncodePart2Component as Own,
    GeneralEncodePointTable, GeneralEncodePointTransform as Transform, GeneralEncodeRegion,
    GeneralEncodeReversibleKernel as Reversible, GeneralEncodeReversibleStep as RoundedStep,
    GeneralEncodeSplit as Split, encode_with_control,
};

use super::*;

const CODERS: [GeneralEncodeBlockCoder; 2] = [
    GeneralEncodeBlockCoder::Classic,
    GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
];

/// A sequence of numbers that looks random.
pub(super) struct Numbers(pub(super) u64);

impl Numbers {
    pub(super) fn below(&mut self, limit: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        let mixed = (self.0 ^ self.0 >> 33).wrapping_mul(0xff51_afd7_ed55_8ccd);
        (((mixed >> 32) * u64::from(limit)) >> 32) as u32
    }

    pub(super) fn one_in(&mut self, count: u32) -> bool {
        self.below(count) == 0
    }

    pub(super) fn among<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len() as u32) as usize]
    }
}

/// The halvings of one axis, finest first, by whether each is high-pass.
pub(super) type Halvings = Vec<bool>;

/// A split, and what becomes of its parts, the low-pass one first.
#[derive(Clone, Debug, PartialEq)]
struct Node {
    split: Split,
    parts: Vec<Node>,
}

impl Node {
    fn leaf() -> Self {
        Self {
            split: Split::None,
            parts: Vec::new(),
        }
    }

    fn new(split: Split, below: &mut dyn FnMut(usize) -> Self) -> Self {
        let parts = match split {
            Split::Both => 4,
            Split::None => 0,
            _ => 2,
        };
        Self {
            split,
            parts: (0..parts).map(below).collect(),
        }
    }

    fn random(numbers: &mut Numbers, depth: u8, first: bool) -> Self {
        let kinds = [
            Split::Vertical,
            Split::Both,
            Split::Horizontal,
            Split::None,
            Split::None,
        ];
        let split = match (depth, first) {
            (0, _) => Split::None,
            (_, true) => numbers.among(&kinds[..3]),
            _ => numbers.among(&kinds),
        };
        Self::new(split, &mut |part| {
            if first && part == 0 {
                Self::leaf()
            } else {
                Self::random(numbers, depth.saturating_sub(1), false)
            }
        })
    }

    fn depth(&self) -> u8 {
        self.parts
            .iter()
            .map(|part| 1 + part.depth())
            .max()
            .unwrap_or(0)
    }

    /// The elements for its parts, which may be `left` deep yet, the last one
    /// first (F.2.5).
    fn describe(&self, left: u8, first: bool, string: &mut Vec<Split>) {
        for (index, part) in self.parts.iter().enumerate().rev() {
            if left > 0 && !(first && index == 0) {
                string.push(part.split);
                part.describe(left - 1, false, string);
            }
        }
    }

    /// Its undivided parts, first to last, without the lowest.
    fn bands(&self, own: (Halvings, Halvings), first: bool, list: &mut Vec<(Halvings, Halvings)>) {
        if self.split == Split::None {
            list.push(own);
            return;
        }
        for (index, part) in self.parts.iter().enumerate() {
            let (mut across, mut down) = own.clone();
            match self.split {
                Split::Both => {
                    across.push(index % 2 == 1);
                    down.push(index / 2 == 1);
                }
                Split::Horizontal => across.push(index == 1),
                _ => down.push(index == 1),
            }
            if !(first && index == 0) {
                part.bands((across, down), false, list);
            }
        }
    }
}

/// Lifting steps as the decoder has them.
#[derive(Clone, Debug)]
pub(super) enum Steps {
    Rounded(Vec<(u8, i16, Vec<i16>)>),
    Real(f64, Vec<Vec<f64>>),
}

/// What is asked of a component's wavelet transform, and what that means.
#[derive(Clone, Debug)]
pub(super) struct Request {
    splits: Vec<Split>,
    depths: Vec<u8>,
    structure: Vec<Split>,
    /// The halvings of each sub-band, in codestream order.
    pub(super) bands: Vec<(Halvings, Halvings)>,
    pub(super) kernel: Option<(bool, Steps)>,
}

impl Request {
    /// Of `levels`, the finest first. A level's depth is what it needs and
    /// `spare` more.
    fn new(levels: &[Node], spare: u8) -> Self {
        let depths: Vec<_> = levels
            .iter()
            .map(|level| (level.depth() + spare).min(3))
            .collect();
        let mut structure = Vec::new();
        let mut before = Vec::new();
        for (index, (level, depth)) in levels.iter().zip(&depths).enumerate() {
            let mut own = Vec::new();
            level.describe(depth - 1, true, &mut own);
            // The levels after one that uses up the string may repeat it.
            let same = !own.is_empty()
                && own == before
                && levels[index..]
                    .iter()
                    .zip(&depths[index..])
                    .all(|(other, depth)| {
                        let mut others = Vec::new();
                        other.describe(depth - 1, true, &mut others);
                        others == before
                    });
            if same {
                break;
            }
            structure.extend(&own);
            before = own;
        }
        let mut bands = Vec::new();
        let mut lowest = (Vec::new(), Vec::new());
        let mut parts = Vec::new();
        for level in levels {
            let mut own = Vec::new();
            level.bands(lowest.clone(), true, &mut own);
            parts.push(own);
            if level.split != Split::Vertical {
                lowest.0.push(false);
            }
            if level.split != Split::Horizontal {
                lowest.1.push(false);
            }
        }
        bands.push(lowest);
        bands.extend(parts.into_iter().rev().flatten());
        Self {
            splits: levels.iter().map(|level| level.split).collect(),
            depths,
            structure,
            bands,
            kernel: None,
        }
    }

    /// The decomposition of Part 1.
    pub(super) fn plain(levels: u8) -> Self {
        let level = Node::new(Split::Both, &mut |_| Node::leaf());
        Self::new(&vec![level; levels.into()], 0)
    }

    pub(super) fn random(numbers: &mut Numbers, levels: u8) -> Self {
        let mut list = Vec::new();
        for _ in 0..levels {
            let depth = 1 + numbers.below(3) as u8;
            let level = match list.last() {
                Some(last) if numbers.one_in(3) => Node::clone(last),
                _ => Node::random(numbers, depth, true),
            };
            list.push(level);
        }
        Self::new(&list, numbers.below(2) as u8)
    }

    pub(super) fn with_kernel(mut self, kernel: (bool, Steps)) -> Self {
        self.kernel = Some(kernel);
        self
    }

    /// The parts of its kernel, for [`own`](Self::own).
    pub(super) fn steps(&self) -> (Vec<RoundedStep<'_>>, Vec<&[f64]>) {
        match &self.kernel {
            Some((_, Steps::Rounded(steps))) => (
                steps
                    .iter()
                    .map(|(exponent, residue, own)| RoundedStep::new(*exponent, *residue, own))
                    .collect(),
                Vec::new(),
            ),
            Some((_, Steps::Real(_, steps))) => {
                (Vec::new(), steps.iter().map(Vec::as_slice).collect())
            }
            None => (Vec::new(), Vec::new()),
        }
    }

    /// What the encoder is asked for, beside `own`.
    pub(super) fn own<'a>(
        &'a self,
        (rounded, real): &'a (Vec<RoundedStep<'a>>, Vec<&'a [f64]>),
        own: Own<'a>,
    ) -> Own<'a> {
        let own = own.with_decomposition(
            Decomposition::new(&self.splits).with_sub_levels(&self.depths, &self.structure),
        );
        match &self.kernel {
            None => own,
            Some((starts_odd, Steps::Rounded(_))) => {
                own.with_kernel(Kernel::Reversible(Reversible::new(*starts_odd, rounded)))
            }
            Some((starts_odd, Steps::Real(scale, _))) => own.with_kernel(Kernel::Irreversible(
                Irreversible::new(*starts_odd, *scale, real),
            )),
        }
    }

    /// Encode planes that each ask for one of these, beside `own` if any.
    fn encode(
        requests: &[Self],
        area: Area,
        planes: &[Plane],
        options: &GeneralEncodeOptions,
        markers: &GeneralEncodeMarkers<'_>,
        own: &[Own<'_>],
    ) -> Result<Vec<u8>, Error> {
        let steps: Vec<_> = requests.iter().map(Self::steps).collect();
        let components: Vec<_> = requests
            .iter()
            .zip(&steps)
            .enumerate()
            .map(|(index, (request, steps))| {
                request.own(steps, own.get(index).copied().unwrap_or_default())
            })
            .collect();
        let part2 = markers.part2.with_components(&components);
        tried(area, planes, options, &markers.with_part2(part2))
    }

    /// One inverse transform of a line (Equations G-2 and G-3 and G.3).
    fn synthesise(&self, start: u64, low: &[f64], high: &[f64]) -> Vec<f64> {
        let Some((starts_odd, Steps::Real(scale, steps))) = &self.kernel else {
            return super::synthesise(start, low, high);
        };
        let length = low.len() + high.len();
        let (mut lows, mut highs) = (low.iter(), high.iter());
        let odd = |place: usize| (start + place as u64) % 2 == 1;
        let mut line: Vec<f64> = (0..length)
            .map(|place| {
                if !odd(place) {
                    lows.next().unwrap() * scale
                } else if length == 1 {
                    highs.next().unwrap() / 2.0
                } else {
                    highs.next().unwrap() / scale
                }
            })
            .collect();
        if length == 1 {
            return vec![if odd(0) { line[0] } else { low[0] }];
        }
        let mut changes = *starts_odd;
        for step in steps.iter().rev() {
            let folded = |place: i64| {
                let period = 2 * (length as i64 - 1);
                let place = place.rem_euclid(period);
                place.min(period - place) as usize
            };
            let sums: Vec<f64> = (0..length as i64)
                .map(|place| {
                    (step.iter().zip(0_i64..))
                        .map(|(factor, k)| {
                            let apart = 2 * k + 1;
                            factor * (line[folded(place - apart)] + line[folded(place + apart)])
                        })
                        .sum()
                })
                .collect();
            for (place, sum) in sums.into_iter().enumerate() {
                if odd(place) == changes {
                    line[place] -= sum;
                }
            }
            changes = !changes;
        }
        line
    }

    /// How far an error of at most one in each coefficient of a band can move
    /// a sample of a line.
    fn gain(&self, line: Span, halvings: &[bool]) -> f64 {
        let mut spans = vec![line];
        for high in halvings {
            let (start, end) = *spans.last().unwrap();
            spans.push(if *high {
                (start / 2, end / 2)
            } else {
                (start.div_ceil(2), end.div_ceil(2))
            });
        }
        let count = length(*spans.last().unwrap());
        let mut sums = vec![0.0_f64; length(line)];
        for at in 0..count {
            let mut own: Vec<_> = (0..count).map(|k| f64::from(u8::from(k == at))).collect();
            for (span, high) in spans.iter().zip(halvings).rev() {
                let other = vec![0.0; length(*span) - own.len()];
                own = if *high {
                    self.synthesise(span.0, &other, &own)
                } else {
                    self.synthesise(span.0, &own, &other)
                };
            }
            for (sum, value) in sums.iter_mut().zip(own) {
                *sum += value.abs();
            }
        }
        sums.into_iter().fold(0.0, f64::max)
    }

    /// The most by which a plane can miss its samples in the worst tile.
    pub(super) fn error(&self, area: Area, plane: &Plane, options: &GeneralEncodeOptions) -> f64 {
        let steps = match &plane.coding {
            Coding::Reversible => return 0.0,
            Coding::Expounded(steps) => steps.clone(),
            Coding::Derived(first) => {
                // Equation E-5 by the halvings of both axes.
                let half = |(across, down): &(Halvings, Halvings)| across.len() + down.len();
                let deepest = half(&self.bands[0]);
                self.bands
                    .iter()
                    .map(|band| {
                        let less = ((deepest as i32 - half(band) as i32) / 2) as i8;
                        step(
                            first.exponent().checked_add_signed(-less).unwrap(),
                            first.mantissa(),
                        )
                    })
                    .collect()
            }
        };
        assert_eq!(steps.len(), self.bands.len());
        let spans = |spans: Vec<Span>, separation: u8| -> Vec<Span> {
            let mut spans: Vec<_> = spans
                .into_iter()
                .map(|span| divided(span, separation.into()))
                .filter(|(start, end)| start < end)
                .collect();
            spans.dedup();
            spans
        };
        let [columns, rows] = area.tiles(options);
        let columns = spans(columns, plane.separation.0);
        let rows = spans(rows, plane.separation.1);
        let gains = |lines: &[Span], down: bool| -> Vec<Vec<f64>> {
            let of = |line: &Span| {
                let mut known: Vec<(&[bool], f64)> = Vec::new();
                self.bands
                    .iter()
                    .map(|(own, other)| {
                        let halvings = if down { other } else { own };
                        if let Some((_, gain)) = known.iter().find(|(own, _)| own == halvings) {
                            return *gain;
                        }
                        let gain = self.gain(*line, halvings);
                        known.push((halvings, gain));
                        gain
                    })
                    .collect()
            };
            lines.iter().map(of).collect()
        };
        let (across, down) = (gains(&columns, false), gains(&rows, true));
        let sizes: Vec<f64> = steps
            .iter()
            .zip(&self.bands)
            .enumerate()
            .map(|(index, (step, (across, down)))| {
                let highs = across.iter().chain(down).filter(|high| **high).count() as i32;
                let power = i32::from(plane.bits) + highs - i32::from(step.exponent());
                let size = 2_f64.powi(power) * (1.0 + f64::from(step.mantissa()) / 2048.0);
                size * plane.missed_steps(index)
            })
            .collect();
        across
            .iter()
            .flat_map(|across| down.iter().map(move |down| across.iter().zip(down)))
            .map(|gains| {
                gains
                    .zip(&sizes)
                    .map(|((across, down), size)| across * down * size)
                    .sum()
            })
            .fold(0.0, f64::max)
    }
}

/// Kernels made up for these tests. None is from the standard.
pub(super) fn rounded_kernels() -> Vec<(bool, Steps)> {
    vec![
        // One step below a wide one that gives the high-pass band no constant.
        (
            false,
            Steps::Rounded(vec![(4, 7, vec![-11, 3]), (3, 3, vec![2, 1])]),
        ),
        // Three steps, the last of which changes odd samples by nothing on a
        // slope.
        (
            true,
            Steps::Rounded(vec![
                (2, 1, vec![-3, 1]),
                (3, 2, vec![1, 1]),
                (4, 5, vec![1, -1]),
            ]),
        ),
        // Even samples first, with coefficients of 16 bits and a residue that
        // rounds away from the nearest.
        (
            false,
            Steps::Rounded(vec![
                (9, 511, vec![300, -300]),
                (3, 4, vec![-7, 3]),
                (5, -3, vec![4, 2, 1]),
            ]),
        ),
        // A lazy transform: no steps at all.
        (false, Steps::Rounded(vec![])),
        // A step without coefficients, which adds its residue.
        (
            true,
            Steps::Rounded(vec![(3, 1, vec![-7, 3]), (0, 1, vec![]), (0, -2, vec![])]),
        ),
    ]
}

/// The steps with the scale that G.2.1.2 (page 97) asks for: the low-pass
/// gain that they give.
fn real_kernel(starts_odd: bool, steps: Vec<Vec<f64>>) -> (bool, Steps) {
    let mut gains = [1.0, 1.0];
    let count = steps.len();
    for (index, step) in steps.iter().enumerate() {
        let changes = usize::from(starts_odd ^ ((count - 1 - index) % 2 == 1));
        gains[changes] += 2.0 * step.iter().sum::<f64>() * gains[1 - changes];
    }
    (starts_odd, Steps::Real(gains[0], steps))
}

pub(super) fn real_kernels() -> Vec<(bool, Steps)> {
    vec![
        // Coefficients of 32 bits.
        real_kernel(false, vec![vec![-0.625], vec![0.375]]),
        real_kernel(
            true,
            vec![vec![-0.4375], vec![0.3125], vec![0.0625, -0.0625]],
        ),
        // And of 64.
        real_kernel(false, vec![vec![-0.6], vec![0.3]]),
        real_kernel(
            true,
            vec![vec![-0.45], vec![0.24, 0.03, -0.01], vec![0.05, 0.02]],
        ),
        real_kernel(false, vec![]),
    ]
}

/// Steps for the sub-bands of a request, from `fine` more bits than the
/// samples have on.
pub(super) fn steps(numbers: &mut Numbers, request: &Request, bits: u8, fine: i8) -> Vec<Step> {
    request
        .bands
        .iter()
        .map(|_| {
            let exponent = bits.saturating_add_signed(fine).clamp(2, 30) + numbers.below(2) as u8;
            step(exponent, numbers.below(2048) as u16)
        })
        .collect()
}

/// Encode, decode, and hold the planes to their errors. Returns the largest
/// error that each may have.
fn assert_comes_back(
    requests: &[Request],
    area: Area,
    planes: &[Plane],
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    own: &[Own<'_>],
) -> Vec<i64> {
    let named = || format!("{area:?} {options:?} {markers:?} {requests:?}");
    let codestream = Request::encode(requests, area, planes, options, markers, own)
        .unwrap_or_else(|error| panic!("{error}: {}", named()));
    let decoded =
        decoded(area, planes, &codestream).unwrap_or_else(|error| panic!("{error}: {}", named()));
    let mut errors: Vec<_> = requests
        .iter()
        .zip(planes)
        .map(|(request, plane)| request.error(area, plane, options))
        .collect();
    mix_errors(&mut errors, planes, options);
    within_errors(planes, &decoded, errors, &named)
}

/// Every structure of up to three levels of up to three splits, on tiles that
/// start anywhere, comes back: whole without quantisation, and otherwise
/// within what its steps allow. The kernels are those of both parts.
#[test]
fn any_structure_and_kernel_comes_back() {
    const CASES: u64 = 300;
    let (mut exact, mut lossy, mut unfit) = (0, 0, 0);
    for seed in 0..CASES {
        let mut numbers = Numbers(seed);
        let area = Area {
            origin: (numbers.below(9), numbers.below(9)),
            size: (1 + numbers.below(60), 1 + numbers.below(45)),
        };
        let levels = numbers.below(4) as u8;
        let count = numbers.among(&[1_u8, 1, 2, 3]);
        let transform = count == 3 && numbers.one_in(2);
        let reversible = numbers.one_in(2);
        let bits = numbers.among(&[1_u8, 2, 5, 8, 8, 12, 16, 19]);
        let mut requests = Vec::new();
        let mut planes = Vec::new();
        for _ in 0..count {
            let mut request = Request::random(&mut numbers, levels);
            let kernels = if reversible {
                rounded_kernels()
            } else {
                real_kernels()
            };
            request.kernel = kernels.into_iter().nth(numbers.below(7) as usize);
            let content = numbers.among(&[Content::Noise, Content::Extremes, Content::Smooth]);
            let separation = if transform || numbers.one_in(2) {
                (1, 1)
            } else {
                (1 << numbers.below(3), 1 << numbers.below(3))
            };
            // Every component has samples.
            let separation = if area
                .sampled(separation)
                .iter()
                .any(|span| length(*span) == 0)
            {
                (1, 1)
            } else {
                separation
            };
            let signed = numbers.one_in(2);
            let mut plane = Plane::new(area, bits, signed, separation, content, seed as u32 + 1);
            if !reversible {
                let fine = numbers.among(&[-3_i8, 0, 4]);
                plane.coding = Coding::Expounded(steps(&mut numbers, &request, bits, fine));
            }
            requests.push(request);
            planes.push(plane);
        }
        let precinct = 3 + numbers.below(4) as u8;
        let mut precincts = [(precinct, precinct); 33];
        if numbers.one_in(2) {
            precincts = [(15, 15); 33];
        }
        let block = |numbers: &mut Numbers| 2 + numbers.below(4) as u8;
        let least = precincts[0].0 - 1;
        let blocks = (
            block(&mut numbers).min(least),
            block(&mut numbers).min(least),
        );
        let mut options = options(levels)
            .with_component_transform(transform)
            .with_block_coder(numbers.among(&CODERS))
            .with_progression(numbers.among(&PROGRESSIONS))
            .with_tile_parts(numbers.among(&TILE_PARTS))
            .with_code_block_exponents(blocks.0, blocks.1)
            .with_precinct_exponents(precincts);
        if numbers.one_in(2) {
            options = options.with_tile_size(10 + numbers.below(30), 10 + numbers.below(30));
        }
        let markers = GeneralEncodeMarkers::default();
        match Request::encode(&requests, area, &planes, &options, &markers, &[]) {
            // Coefficients of more bits than a code-block can hold.
            Err(
                Error::MagnitudeOverflow { .. }
                | Error::InvalidParameter {
                    parameter: "guard_bits" | "quantization",
                    ..
                },
            ) if bits > 8 => {
                unfit += 1;
                continue;
            }
            Err(error) => panic!("seed {seed}: {error}: {planes:?}", planes = requests),
            Ok(_) => {}
        }
        let errors = std::panic::catch_unwind(|| {
            assert_comes_back(&requests, area, &planes, &options, &markers, &[])
        })
        .unwrap_or_else(|_| panic!("seed {seed}"));
        if reversible {
            exact += 1;
        } else {
            lossy += u64::from(errors.iter().any(|error| *error > 0));
        }
    }
    assert!(exact * 3 > CASES && lossy * 5 > CASES, "{exact} {lossy}");
    assert!(unfit * 20 < CASES, "{unfit}");
}

/// Irreversible kernels with numbers of any size: whatever the encoder admits
/// this project's decoder reads, with every coding pass and with few, on a flat
/// image too, whose coefficients are all zero.
#[test]
fn kernels_of_any_size_decode_or_are_refused() {
    const CASES: u64 = 1000;
    let area = Area::from((37, 26));
    let (mut admitted, mut refused, mut unfit) = (0_u64, 0, 0);
    for seed in 0..CASES {
        let mut numbers = Numbers(seed);
        let number = |numbers: &mut Numbers| {
            let size = numbers.among(&[1, 3, 7, 40, 308]);
            let exponent = numbers.below(2 * size + 1) as i32 - size as i32;
            let sign = numbers.among(&[1.0, -1.0]);
            sign * (1.0 + f64::from(numbers.below(1000)) / 1000.0) * 10_f64.powi(exponent)
        };
        let mut lifts = vec![vec![-0.875, 0.375]];
        for _ in 0..numbers.below(4) {
            let factor = number(&mut numbers);
            lifts.push(match numbers.below(3) {
                0 => vec![factor, -factor],
                1 => vec![factor, 0.3, -factor],
                _ => vec![factor],
            });
        }
        if numbers.one_in(3) {
            lifts.remove(0);
        }
        // G.2.1 as the encoder has it, if it can be met.
        let kernel = real_kernel(false, lifts);
        let levels = numbers.among(&[1_u8, 2, 5, 32]);
        let request = if levels < 5 && numbers.one_in(2) {
            Request::random(&mut numbers, levels)
        } else {
            Request::plain(levels)
        };
        let request = request.with_kernel(kernel);
        let bits = numbers.among(&[1_u8, 8, 16, 17, 27]);
        let content = numbers.among(&[Content::Noise, Content::Extremes, Content::Smooth]);
        let mut plane = Plane::new(area, bits, false, (1, 1), content, 5);
        if numbers.one_in(2) {
            plane.samples.fill(0);
        }
        let fine = numbers.among(&[-6_i8, 0, 3]);
        plane.coding = Coding::Expounded(steps(&mut numbers, &request, bits, fine));
        let planes = [plane];
        let requests = [request];
        for layers in [
            GeneralEncodeLayers::One,
            GeneralEncodeLayers::Passes(&[2]),
            GeneralEncodeLayers::MillibitsPerSample(&[1500]),
        ] {
            let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
            let options = options(levels);
            match Request::encode(&requests, area, &planes, &options, &markers, &[]) {
                Ok(codestream) => {
                    admitted += 1;
                    decoded(area, &planes, &codestream)
                        .unwrap_or_else(|error| panic!("seed {seed}: {error}: {requests:?}"));
                }
                Err(Error::InvalidParameter {
                    parameter: "kernel",
                    ..
                }) => refused += 1,
                Err(
                    Error::MagnitudeOverflow { .. }
                    | Error::LayerTargetTooSmall { .. }
                    | Error::InvalidParameter {
                        parameter: "guard_bits" | "quantization",
                        ..
                    },
                ) => unfit += 1,
                Err(error) => panic!("seed {seed}: {error}: {requests:?}"),
            }
        }
    }
    assert!(
        admitted > CASES / 2 && refused > CASES / 2,
        "{admitted} {refused} {unfit}"
    );
}

/// Two levels: one split across alone with its high-pass part split down and
/// across again, and one split both ways with parts of every kind.
fn uneven() -> Request {
    let leaf = |split| Node::new(split, &mut |_| Node::leaf());
    let first = Node::new(Split::Horizontal, &mut |part| match part {
        0 => Node::leaf(),
        _ => Node::new(Split::Vertical, &mut |part| match part {
            0 => leaf(Split::Horizontal),
            _ => Node::leaf(),
        }),
    });
    let second = Node::new(Split::Both, &mut |part| {
        leaf([Split::None, Split::Vertical, Split::Both, Split::Horizontal][part])
    });
    Request::new(&[first, second], 0)
}

/// Every split of every level down to the third, the least and the most bits
/// that the encoder takes, and the ends of their range, without quantisation.
#[test]
fn full_structures_come_back_at_the_ends_of_the_precisions() {
    let full = |levels: usize, depth: u8| Request {
        structure: Vec::new(),
        ..Request::new(
            &vec![
                Node::new(Split::Both, &mut |part| {
                    fn whole(left: u8) -> Node {
                        match left {
                            0 => Node::leaf(),
                            _ => Node::new(Split::Both, &mut |_| whole(left - 1)),
                        }
                    }
                    if part == 0 {
                        Node::leaf()
                    } else {
                        whole(depth - 1)
                    }
                });
                levels
            ],
            0,
        )
    };
    let area = Area {
        origin: (3, 6),
        size: (70, 53),
    };
    for (levels, depth) in [(1, 3), (3, 2), (2, 3)] {
        for bits in [1, 2, 3, 8, 16, 21] {
            for signed in [false, true] {
                for (seed, content) in (1..).zip([Content::Noise, Content::Extremes]) {
                    let plane = Plane::new(area, bits, signed, (1, 1), content, seed);
                    let planes = core::slice::from_ref(&plane);
                    let requests = [full(levels, depth)];
                    let options = options(levels as u8);
                    let markers = GeneralEncodeMarkers::default();
                    assert_comes_back(&requests, area, planes, &options, &markers, &[]);
                }
            }
        }
    }
    // Part 1's own split of 27 bits leaves room for no more gain than one
    // split of either direction has.
    let one = Request::new(&[Node::new(Split::Vertical, &mut |_| Node::leaf())], 0);
    let plane = Plane::new(area, 27, false, (1, 1), Content::Extremes, 0);
    let markers = GeneralEncodeMarkers::default();
    let planes = core::slice::from_ref(&plane);
    assert_comes_back(&[one], area, planes, &options(1), &markers, &[]);
    let refused = Request::encode(&[full(2, 3)], area, planes, &options(2), &markers, &[]);
    assert!(
        matches!(
            refused,
            Err(Error::InvalidParameter {
                parameter: "quantization",
                component: Some(0),
                ..
            })
        ),
        "{refused:?}"
    );
}

/// A derived step holds for a decomposition that splits every sub-band both
/// ways, by how often it does.
#[test]
fn derived_steps_reach_the_sub_levels() {
    let area = Area {
        origin: (1, 0),
        size: (61, 47),
    };
    let leaf = |split| Node::new(split, &mut |_| Node::leaf());
    let level = Node::new(Split::Both, &mut |part| match part {
        0 | 3 => Node::leaf(),
        _ => leaf(Split::Both),
    });
    for exponent in [5, 9, 14] {
        let request = Request::new(&[level.clone(), leaf(Split::Both), level.clone()], 0);
        let plane = Plane::new(area, 8, false, (1, 1), Content::Noise, 3)
            .coded(Coding::Derived(step(exponent, 700)));
        let planes = core::slice::from_ref(&plane);
        let markers = GeneralEncodeMarkers::default();
        let errors = assert_comes_back(&[request], area, planes, &options(3), &markers, &[]);
        assert_eq!(errors[0] > 2, exponent < 14, "{errors:?}");
    }
}

/// Decompositions and kernels unlike in each component, with every other
/// extension, block coder, progression, tile-part division, optional marker,
/// layer and region of interest beside them.
#[test]
fn shapes_go_with_the_rest_of_the_encoder() {
    let area = Area {
        origin: (5, 3),
        size: (71, 58),
    };
    let leaf = |split| Node::new(split, &mut |_| Node::leaf());
    // This one has a level more than the rest.
    let three = [Split::Horizontal, Split::Both, Split::Vertical].map(leaf);
    let other = Request::new(&three, 0);
    let mut plain = Request::new(&[leaf(Split::Both), leaf(Split::Both)], 0);
    plain.structure.clear();
    let requests = [
        uneven().with_kernel(rounded_kernels()[1].clone()),
        other,
        uneven().with_kernel(real_kernels()[1].clone()),
        plain.clone().with_kernel(real_kernels()[3].clone()),
        plain,
    ];
    let identity = [0, 255];
    let table = Transform::Table(GeneralEncodePointTable::new(8, &identity, 11));
    let deadzones: Vec<_> = (0..requests[2].bands.len() as i16)
        .map(|band| 3000 * (band - 4))
        .collect();
    let own = [
        Own::default().with_point_transform(Transform::SignMagnitude),
        Own::default().with_point_transform(table),
        Own::default().with_deadzone(Deadzone::Expounded(&deadzones)),
        Own::default().with_trellis(true),
        Own::default(),
    ];
    let part2 = Part2::default().with_dc_offsets(Offsets::Signed16(&[-20, 900, 40, 7, 128]));
    let mut numbers = Numbers(8);
    let mut fine = |request: &Request| Coding::Expounded(steps(&mut numbers, request, 9, 0));
    let mut planes = [
        Plane::new(area, 10, true, (1, 1), Content::Noise, 1),
        Plane::new(area, 8, false, (2, 1), Content::Smooth, 2)
            .with_own(options(3).with_code_block_exponents(3, 5).coding()),
        Plane::new(area, 9, true, (1, 2), Content::Extremes, 3).coded(fine(&requests[2])),
        Plane::new(area, 9, false, (2, 2), Content::Noise, 4).coded(fine(&requests[3])),
        Plane::new(area, 8, false, (1, 1), Content::Noise, 5),
    ];
    planes[2].deadzones.clone_from(&deadzones);
    planes[3].trellis = true;
    let mut same = None;
    for coder in CODERS {
        for progression in PROGRESSIONS {
            for tile_parts in TILE_PARTS {
                let options = options(2)
                    .with_block_coder(coder)
                    .with_progression(progression)
                    .with_tile_parts(tile_parts)
                    .with_tile_size(33, 29)
                    .with_code_block_exponents(4, 3);
                let markers = GeneralEncodeMarkers::default()
                    .with_part2(part2)
                    .with_quality_layers(GeneralEncodeLayers::Passes(&[2, 5, 255]))
                    .with_start_of_packet(true)
                    .with_tile_part_lengths(true)
                    .with_packet_lengths(true)
                    .with_packet_headers(GeneralEncodePacketHeaders::TilePartHeaders);
                assert_comes_back(&requests, area, &planes, &options, &markers, &own);
                let codestream =
                    Request::encode(&requests, area, &planes, &options, &markers, &own).unwrap();
                let found = decoded(area, &planes, &codestream).unwrap();
                assert!(found == *same.get_or_insert_with(|| found.clone()));
            }
        }
    }
}

/// A region of interest comes first and changes nothing once all passes are
/// there.
#[test]
fn a_region_comes_before_the_rest_of_any_shape() {
    let area = Area::from((96, 80));
    let mask: Vec<u8> = (0..96 * 80)
        .map(|place: usize| u8::from((30..60).contains(&(place % 96)) && place / 96 >= 50))
        .collect();
    let region = GeneralEncodeRegion::Mask {
        samples: &mask,
        stride_bytes: 96,
    };
    for (request, coding) in [
        (uneven(), Coding::Reversible),
        (
            uneven().with_kernel(rounded_kernels()[0].clone()),
            Coding::Reversible,
        ),
        (
            uneven().with_kernel(real_kernels()[3].clone()),
            Coding::Expounded(vec![step(12, 5); uneven().bands.len()]),
        ),
    ] {
        let plane = Plane::new(area, 8, false, (1, 1), Content::Noise, 4).coded(coding);
        let quantization = match &plane.coding {
            Coding::Expounded(steps) => GeneralEncodeQuantization::ScalarExpounded(steps),
            _ => GeneralEncodeQuantization::Reversible,
        };
        let planes = core::slice::from_ref(&plane);
        let steps = request.steps();
        let own = [request.own(&steps, Own::default())];
        let part2 = Part2::default().with_components(&own);
        let components = [GeneralEncodeComponent::new(8, false, &plane.samples, 96)
            .with_quantization(quantization)
            .with_region(region)];
        let image = GeneralEncodeImage::new(96, 80, &components);
        for coder in CODERS {
            let options = options(2).with_block_coder(coder);
            let encode = |layers| {
                let markers = GeneralEncodeMarkers::default()
                    .with_part2(part2)
                    .with_quality_layers(layers);
                let codestream = encode_with_markers(&image, &options, &markers).unwrap();
                decoded(area, planes, &codestream).unwrap().remove(0)
            };
            let errors = |found: &[u8]| {
                let mut most = [0_u8; 2];
                for ((one, other), mark) in found.iter().zip(&plane.samples).zip(&mask) {
                    let most = &mut most[usize::from(*mark)];
                    *most = (*most).max(one.abs_diff(*other));
                }
                most
            };
            let whole = errors(&encode(GeneralEncodeLayers::Passes(&[255])));
            let least = u8::from(!matches!(plane.coding, Coding::Reversible));
            assert!(whole.iter().all(|error| *error <= least), "{whole:?}");
            // As many bytes as the region needs, and a few more.
            let part = errors(&encode(GeneralEncodeLayers::MillibitsPerSample(&[5000])));
            assert!(
                part[1] <= 1 && part[0] > 10,
                "{coder:?} {part:?} {request:?}"
            );
        }
    }
}

/// Rate control stays under its targets of bytes, and comes near those of
/// quality, by the errors that it counts in the image. Quality has no targets
/// for a reversible transform of Part 2.
#[test]
fn targets_hold_for_any_shape() {
    let area = Area::from((200, 160));
    let mut plane = Plane::new(area, 8, false, (1, 1), Content::Smooth, 4);
    for (place, sample) in plane.samples.iter_mut().enumerate() {
        let (x, y) = (place % 200, place / 200);
        let texture = (x * x / 40 + y * 3) % 64 + (place * 7919 % 13);
        *sample = (texture + x / 2 + y / 3) as u8;
    }
    for (request, coding) in [
        (uneven(), Coding::Reversible),
        (
            uneven().with_kernel(rounded_kernels()[0].clone()),
            Coding::Reversible,
        ),
        (
            uneven(),
            Coding::Expounded(vec![step(10, 0); uneven().bands.len()]),
        ),
        (
            uneven().with_kernel(real_kernels()[2].clone()),
            Coding::Expounded(vec![step(10, 0); uneven().bands.len()]),
        ),
        (
            uneven().with_kernel(real_kernels()[3].clone()),
            Coding::Expounded(vec![step(10, 0); uneven().bands.len()]),
        ),
    ] {
        let reversible = matches!(coding, Coding::Reversible);
        let plane = plane.clone().coded(coding);
        let planes = core::slice::from_ref(&plane);
        let requests = [request];
        let encode = |layers: GeneralEncodeLayers<'_>| {
            let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
            Request::encode(&requests, area, planes, &options(2), &markers, &[])
        };
        let quality = |codestream: &[u8]| {
            let found = decoded(area, planes, codestream).unwrap().remove(0);
            let squares: f64 = found
                .iter()
                .zip(&plane.samples)
                .map(|(one, other)| f64::from(one.abs_diff(*other)).powi(2))
                .sum();
            10.0 * (255.0 * 255.0 * found.len() as f64 / squares).log10()
        };
        let mut last = 0.0;
        for rate in [500, 1000, 2000] {
            let targets = [rate];
            let codestream = encode(GeneralEncodeLayers::MillibitsPerSample(&targets)).unwrap();
            assert!(codestream.len() * 8 <= 200 * 160 * rate as usize / 1000);
            let found = quality(&codestream);
            assert!(found > last + 1.0, "{last} {found}");
            last = found;
        }
        for target in [25_000, 33_000, 40_000] {
            let targets = [target];
            let codestream = encode(GeneralEncodeLayers::PsnrMillidecibels(&targets));
            if reversible {
                assert!(matches!(
                    codestream,
                    Err(Error::InvalidParameter {
                        parameter: "quality_layers",
                        ..
                    })
                ));
                continue;
            }
            let found = quality(&codestream.unwrap());
            // As near as Part 1's transforms come to a target.
            let above = found - f64::from(target) / 1000.0;
            assert!((-0.3..0.8).contains(&above), "{target} {found}");
        }
    }
}

/// Every number of threads writes the same bytes, on tiles of their own and
/// on the code-blocks of one.
#[test]
fn threads_do_not_change_the_codestream() {
    let requests = [
        uneven().with_kernel(real_kernels()[3].clone()),
        uneven(),
        uneven().with_kernel(real_kernels()[1].clone()),
    ];
    let steps: Vec<_> = requests.iter().map(Request::steps).collect();
    let own: Vec<_> = requests
        .iter()
        .zip(&steps)
        .map(|(request, steps)| request.own(steps, Own::default()))
        .collect();
    let part2 = Part2::default().with_components(&own);
    let planes =
        [1, 2, 3].map(|seed| Plane::new((600, 500), 10, false, (1, 1), Content::Noise, seed));
    let sizes = vec![step(12, 0); requests[0].bands.len()];
    let components = planes.each_ref().map(|plane| {
        GeneralEncodeComponent::new(10, false, &plane.samples, 1200)
            .with_quantization(GeneralEncodeQuantization::ScalarExpounded(&sizes))
    });
    let image = GeneralEncodeImage::new(600, 500, &components);
    let plain = GeneralEncodeMarkers::default().with_part2(part2);
    for options in [options(2), options(2).with_tile_size(150, 250)] {
        let options = options.with_component_transform(true);
        for layers in [
            GeneralEncodeLayers::default(),
            GeneralEncodeLayers::MillibitsPerSample(&[300, 2000]),
            GeneralEncodeLayers::PsnrMillidecibels(&[20_000, 35_000]),
        ] {
            let markers = plain.with_quality_layers(layers);
            let encode = |threads| {
                let control = GeneralEncodeControl::default().with_max_threads(threads);
                encode_with_control(&image, &options, &markers, &control).unwrap()
            };
            let one = encode(1);
            for threads in [2, 3, 7] {
                assert!(encode(threads) == one, "{threads} threads");
            }
        }
    }
}
