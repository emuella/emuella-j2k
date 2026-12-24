//! The start of the arithmetic coding bypass of ISO/IEC 15444-2 Annex P, and
//! all the extensions of Part 2 beside each other and beside what Part 1 and
//! Part 15 have, through the public decoder.

use emuella_j2k_codestream::general_encode::{
    GeneralEncodeArray as Array, GeneralEncodeBypassStart as Start,
    GeneralEncodeComponentCollection as Collection, GeneralEncodeComponentStage as Stage,
    GeneralEncodeControl, GeneralEncodeDcOffsets as Offsets, GeneralEncodeDeadzone as Deadzone,
    GeneralEncodeError as Error, GeneralEncodeLayers as Layers, GeneralEncodePart2 as Part2,
    GeneralEncodePart2Component as Own, GeneralEncodePointTable,
    GeneralEncodePointTransform as Transform, GeneralEncodeRegion, component_depths,
    encode_with_control,
};

use super::wavelet::{Numbers, Request, real_kernels, rounded_kernels, steps};
use super::*;

const STARTS: [Start; 3] = [
    Start::SecondBitplane,
    Start::ThirdBitplane,
    Start::FourthBitplane,
];
const BYPASS: GeneralEncodeCodeBlockStyle = GeneralEncodeCodeBlockStyle::BYPASS;
/// The styles that may go with a bypass.
const OTHERS: [GeneralEncodeCodeBlockStyle; 5] = [
    GeneralEncodeCodeBlockStyle::RESET_CONTEXTS,
    GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS,
    GeneralEncodeCodeBlockStyle::VERTICALLY_CAUSAL,
    GeneralEncodeCodeBlockStyle::PREDICTABLE_TERMINATION,
    GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS,
];

fn from(start: Start) -> GeneralEncodeMarkers<'static> {
    GeneralEncodeMarkers::default().with_part2(Part2::default().with_bypass_start(start))
}

/// What follows the first SOD marker.
fn packets(codestream: &[u8]) -> &[u8] {
    let sod = |bytes: &[u8]| bytes == [0xff, 0x93];
    &codestream[codestream.windows(2).position(sod).unwrap()..]
}

/// Every start with every style beside it, from one bit to the most, comes
/// back whole, in one layer and in several that end within raw segments and
/// between them. No two starts write the same bytes where the code-blocks have
/// bit-planes for all.
#[test]
fn every_start_comes_back_in_every_style() {
    let area = Area {
        origin: (3, 5),
        size: (45, 38),
    };
    for mask in 0..1_u32 << OTHERS.len() {
        let mut style = BYPASS;
        for (bit, other) in OTHERS.iter().enumerate() {
            if mask >> bit & 1 != 0 {
                style = style.with(*other);
            }
        }
        let options = options(1)
            .with_code_block_style(style)
            .with_code_block_exponents(4, 5);
        for (bits, content) in [
            (1, Content::Noise),
            (4, Content::Extremes),
            (9, Content::Noise),
            (16, Content::Smooth),
            (27, Content::Extremes),
            (27, Content::Noise),
        ] {
            let plane = Plane::new(area, bits, mask % 2 == 1, (1, 1), content, 7);
            let planes = core::slice::from_ref(&plane);
            for layers in [Layers::One, Layers::Passes(&[1, 3, 5, 6, 8, 11, 255])] {
                let plain = GeneralEncodeMarkers::default().with_quality_layers(layers);
                let mut written = vec![marked(area, planes, &options, &plain)];
                for start in STARTS {
                    let markers = from(start).with_quality_layers(layers);
                    assert_marked_round_trip(area, planes, &options, &markers);
                    written.push(marked(area, planes, &options, &markers));
                }
                if bits >= 9 && matches!(content, Content::Noise) {
                    let mut data: Vec<_> = written.iter().map(|one| packets(one)).collect();
                    data.sort_unstable();
                    data.dedup();
                    assert_eq!(data.len(), 4);
                }
            }
        }
    }
}

/// Targets of size and quality hold for every start, by the lengths and the
/// errors of passes that end where the segments of that start do.
#[test]
fn targets_hold_for_every_start() {
    let area = Area::from((200, 160));
    let mut plane = Plane::new(area, 8, false, (1, 1), Content::Smooth, 4);
    for (place, sample) in plane.samples.iter_mut().enumerate() {
        let (x, y) = (place % 200, place / 200);
        *sample = ((x * x / 30 + y * 5) % 90 + (place * 6151 % 23) + x / 2 + y / 4) as u8;
    }
    let quality = |codestream: &[u8]| {
        let found = decoded(area, core::slice::from_ref(&plane), codestream)
            .unwrap()
            .remove(0);
        let squares: f64 = found
            .iter()
            .zip(&plane.samples)
            .map(|(one, other)| f64::from(one.abs_diff(*other)).powi(2))
            .sum();
        10.0 * (255.0 * 255.0 * found.len() as f64 / squares).log10()
    };
    for coding in [Coding::Reversible, Coding::Derived(step(11, 0))] {
        let planes = [plane.clone().coded(coding)];
        for style in [
            BYPASS,
            BYPASS.with(GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS),
        ] {
            let options = options(4).with_code_block_style(style);
            for start in STARTS {
                let encode = |layers: Layers<'_>| {
                    let markers = from(start).with_quality_layers(layers);
                    marked(area, &planes, &options, &markers)
                };
                let mut last = 0.0;
                for rate in [500, 1500, 3000] {
                    let targets = [rate];
                    let codestream = encode(Layers::MillibitsPerSample(&targets));
                    let limit = 200 * 160 * rate as usize / 8000;
                    // The search gets near its target.
                    let taken = codestream.len();
                    assert!(
                        (limit - limit / 10..=limit).contains(&taken),
                        "{start:?} {taken} {limit}"
                    );
                    let found = quality(&codestream);
                    assert!(found > last + 1.0, "{last} {found}");
                    last = found;
                }
                for target in [25_000, 33_000, 40_000] {
                    let targets = [target];
                    let found = quality(&encode(Layers::PsnrMillidecibels(&targets)));
                    let above = found - f64::from(target) / 1000.0;
                    assert!((-0.3..0.8).contains(&above), "{start:?} {target} {found}");
                }
            }
        }
    }
}

/// The bits of what a case uses, in the order of [`NAMES`].
const NAMES: [&str; 9] = [
    "point transform",
    "component stage",
    "DC offsets",
    "decomposition",
    "kernel",
    "deadzone",
    "trellis",
    "bypass start",
    "component transform",
];

/// What one component of a case has beside its samples.
struct Choice {
    request: Request,
    transform: Option<u8>,
    deadzones: Vec<i16>,
    region: bool,
}

/// The straight line of a table from all codes of `bits + more` bits to all
/// samples of `bits` bits.
struct Line {
    bits: u8,
    more: u8,
}

impl Line {
    /// The highest sample and the highest code.
    fn tops(&self) -> [i64; 2] {
        [self.bits, self.bits + self.more].map(|bits| (1 << bits) - 1)
    }

    /// The sample nearest to what the line has at `code`, or at the end of the
    /// range that `code` is past. No code lies half-way between two samples.
    fn sample(&self, code: i64) -> i64 {
        let [samples, codes] = self.tops();
        (2 * code.clamp(0, codes) * samples + codes) / (2 * codes)
    }

    /// The samples of codes up to `missed` from that of `sample`, which is the
    /// middle one, or the lower of two, of those that give it. The lowest and the
    /// highest sample have about half as many codes as the others, so fewer steps
    /// from theirs lead to another sample.
    fn around(&self, sample: i64, missed: i64) -> core::ops::RangeInclusive<i64> {
        let [samples, codes] = self.tops();
        // The first code of a sample is the first past the half-way point.
        let first = |sample: i64| ((2 * sample - 1) * codes / (2 * samples) + 1).max(0);
        let last = (first(sample + 1) - 1).min(codes);
        let first = if sample == 0 { 0 } else { first(sample) };
        let code = (first + last) / 2;
        self.sample(code - missed)..=self.sample(code + missed)
    }
}

/// The lowest and the highest sample of 8 bits have 5 codes of 11 bits, and most
/// others have 8. Three steps from the middle lead to the next at the ends, and
/// four elsewhere.
#[test]
fn a_line_has_fewer_codes_at_its_ends() {
    let line = Line { bits: 8, more: 3 };
    for (sample, missed, expected) in [
        (0, 2, 0..=0),
        (0, 3, 0..=1),
        (255, 2, 255..=255),
        (255, 3, 254..=255),
        (100, 3, 100..=100),
        (100, 4, 99..=100),
        (100, 5, 99..=101),
    ] {
        assert_eq!(line.around(sample, missed), expected);
    }
    let codes = |sample| {
        (0..2048)
            .filter(|code| line.sample(*code) == sample)
            .count()
    };
    assert_eq!([0, 100, 255].map(codes), [5, 8, 5]);
}

/// Images whose components draw their extensions, block coders, styles and
/// levels each for itself, under any tile grid, progression, tile-parts, layers
/// and markers. Every sample is held to what the steps, the synthesis filters,
/// the stage and the curve allow, and those of an image without quantisation to
/// none. Neither the number of threads nor a region of interest changes a
/// sample.
#[test]
fn all_extensions_go_together() {
    const CASES: u64 = 2400;
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
    let found: Vec<Option<u32>> = std::thread::scope(|scope| {
        let parts = (0..threads).map(|part| {
            scope.spawn(move || {
                let seeds = (part as u64..CASES).step_by(threads);
                seeds.map(one_together).collect::<Vec<_>>()
            })
        });
        let parts: Vec<_> = parts.collect();
        let found = parts.into_iter().flat_map(|part| part.join().unwrap());
        found.collect()
    });
    let mut pairs = [[0_u32; NAMES.len()]; NAMES.len()];
    let (mut most, mut unfit) = (0, 0_u64);
    for used in found {
        let Some(used) = used else {
            unfit += 1;
            continue;
        };
        most = most.max(used.count_ones());
        for (one, row) in pairs.iter_mut().enumerate() {
            for (other, count) in row.iter_mut().enumerate() {
                *count += used >> one & used >> other & 1;
            }
        }
    }
    assert!(most >= 7, "{most}");
    assert!(unfit * 10 < CASES, "{unfit}");
    // Every pair that the encoder admits came up.
    for (one, row) in pairs.iter().enumerate() {
        for (other, count) in row.iter().enumerate() {
            let excluded = [(1, 2), (1, 8)];
            let excluded = excluded.contains(&(one, other)) || excluded.contains(&(other, one));
            assert_eq!(*count == 0, excluded, "{} {}", NAMES[one], NAMES[other]);
        }
    }
}

/// One case of [`all_extensions_go_together`]. Returns what it uses, or nothing
/// where its coefficients have more bits than a code-block can hold.
fn one_together(seed: u64) -> Option<u32> {
    let mut numbers = Numbers(seed.wrapping_mul(0x9e37_79b9));
    let numbers = &mut numbers;
    let mut used = 0;
    let area = Area {
        origin: (numbers.below(9), numbers.below(9)),
        size: (8 + numbers.below(50), 8 + numbers.below(40)),
    };
    let count = 1 + numbers.below(4) as usize;
    let staged = count > 1 && numbers.one_in(2);
    let transform = !staged && count > 2 && numbers.one_in(2);
    let offset = !staged && numbers.one_in(2);
    let reversible = !staged && numbers.one_in(2);
    let start = numbers.one_in(2).then(|| numbers.among(&STARTS));
    used |= u32::from(staged) << 1 | u32::from(offset) << 2;
    used |= u32::from(start.is_some()) << 7 | u32::from(transform) << 8;
    let separation = numbers.among(&[(1, 1), (1, 1), (2, 1), (2, 2)]);
    let shared_bits = numbers.among(&[1_u8, 6, 8, 8, 10, 12]);

    let mut planes = Vec::new();
    let mut choices = Vec::new();
    for index in 0..count {
        let levels = numbers.below(3) as u8;
        // The parts that a deeper structure than Part 1's has.
        let mut request = if numbers.one_in(2) {
            used |= 1 << 3;
            Request::random(numbers, levels)
        } else {
            Request::plain(levels)
        };
        if numbers.one_in(2) {
            let kernels = if reversible {
                rounded_kernels()
            } else {
                real_kernels()
            };
            request.kernel = Some(numbers.among(&[0, 1, 2, 3, 4]))
                .and_then(|which: usize| kernels.into_iter().nth(which));
            used |= 1 << 4;
        }
        let content = numbers.among(&[Content::Noise, Content::Extremes, Content::Smooth]);
        let (bits, separation) = if transform || numbers.one_in(2) {
            (shared_bits, separation)
        } else {
            let bits = numbers.among(&[1_u8, 4, 8, 11, 16]);
            (bits, if staged { separation } else { (1, 1) })
        };
        let signed = numbers.one_in(3);
        let mut plane = Plane::new(area, bits, signed, separation, content, index as u32 + 3);
        // The first gives back what went in. The other has three bits more to
        // say it with, which cost those of the decoder's range.
        let point = match numbers.below(4) {
            0 => Some(0),
            1 if !transform && !signed && bits > 1 => Some(3),
            _ => None,
        };
        used |= u32::from(point.is_some());
        let bypassed = start.is_some() && (index == 0 || numbers.one_in(2));
        let coder = if bypassed {
            GeneralEncodeBlockCoder::Classic
        } else {
            numbers.among(&[
                GeneralEncodeBlockCoder::Classic,
                GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup),
                GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Refinement),
                GeneralEncodeBlockCoder::Mixed(GeneralEncodeHtPasses::Refinement),
            ])
        };
        let mut style = GeneralEncodeCodeBlockStyle::NONE;
        if matches!(coder, GeneralEncodeBlockCoder::Classic) {
            for other in OTHERS {
                if numbers.one_in(4) {
                    style = style.with(other);
                }
            }
            if bypassed {
                style = style.with(BYPASS);
            }
        }
        plane.own = Some(
            options(levels)
                .with_block_coder(coder)
                .with_code_block_style(style)
                .with_code_block_exponents(2 + numbers.below(4) as u8, 2 + numbers.below(4) as u8)
                .coding(),
        );
        let mut deadzones = Vec::new();
        if !reversible {
            match numbers.below(3) {
                0 => {
                    plane.trellis = true;
                    used |= 1 << 6;
                }
                1 => {
                    let adjustment = |_: &_| (numbers.below(40_000) as i32 - 25_000) as i16;
                    deadzones = request.bands.iter().map(adjustment).collect();
                    used |= 1 << 5;
                }
                _ => {}
            }
        }
        plane.deadzones.clone_from(&deadzones);
        planes.push(plane);
        choices.push(Choice {
            request,
            transform: point,
            deadzones,
            region: numbers.one_in(4),
        });
    }

    // Tables of a straight line from no more than all to all.
    let identities: Vec<_> = planes
        .iter()
        .map(|plane| [0, (1_u32 << plane.bits) - 1])
        .collect();
    let lifting: Vec<_> = choices.iter().map(|own| own.request.steps()).collect();
    let mut own = Vec::new();
    for (index, choice) in choices.iter().enumerate() {
        let mut part = Own::default().with_trellis(planes[index].trellis);
        if !choice.deadzones.is_empty() {
            part = part.with_deadzone(Deadzone::Expounded(&choice.deadzones));
        }
        let bits = planes[index].bits;
        part = match choice.transform {
            None => part,
            Some(0) => part.with_point_transform(Transform::SignMagnitude),
            Some(more) => part.with_point_transform(Transform::Table(
                GeneralEncodePointTable::new(bits, &identities[index], bits + more),
            )),
        };
        own.push(choice.request.own(&lifting[index], part));
    }
    let coded_bits: Vec<_> = planes
        .iter()
        .zip(&choices)
        .map(|(plane, choice)| plane.bits + choice.transform.unwrap_or(0))
        .collect();
    let mut part2 = Part2::default().with_components(&own);
    if let Some(start) = start {
        part2 = part2.with_bypass_start(start);
    }
    // Half of the range, more or less, for samples that are not signed.
    let offsets: Vec<i16> = planes
        .iter()
        .zip(&coded_bits)
        .map(|(plane, bits)| {
            let half = 1_i32 << (bits - 1);
            let shift = if plane.signed || *bits > 15 { 0 } else { half };
            (shift + half * (numbers.below(5) as i32 - 2) / 8).min(32_767) as i16
        })
        .collect();
    if offset {
        part2 = part2.with_dc_offsets(Offsets::Signed16(&offsets));
        for plane in &mut planes {
            plane.reach = 2.0;
        }
    }
    // The first and the last component turned together, by an angle that some
    // tangent of a half has, and the rest as they are.
    let last = count as u16 - 1;
    let tangent = f64::from(numbers.below(9)) / 8.0;
    let (cosine, sine) = (
        (1.0 - tangent * tangent) / (1.0 + tangent * tangent),
        2.0 * tangent / (1.0 + tangent * tangent),
    );
    let rotation = [cosine, -sine, sine, cosine];
    let ends = [0, last];
    let halves: Vec<f32> = coded_bits
        .iter()
        .zip(&planes)
        .map(|(bits, plane)| {
            if plane.signed {
                0.0
            } else {
                2_f32.powi(i32::from(*bits) - 1)
            }
        })
        .collect();
    let end_halves = [halves[0], halves[count - 1]];
    let middle: Vec<u16> = (1..last).collect();
    let mut collections = Vec::new();
    if staged {
        collections.push(
            Collection::new(&ends, &ends)
                .with_array(Array::Float64(&rotation))
                .with_offsets(Array::Float32(&end_halves)),
        );
        if !middle.is_empty() {
            collections.push(
                Collection::new(&middle, &middle)
                    .with_offsets(Array::Float32(&halves[1..count - 1])),
            );
        }
        // Those that are turned have one sampling.
        let first = planes[0].separation;
        let plane = &mut planes[count - 1];
        if plane.separation != first {
            *plane = Plane {
                samples: Plane::new(area, plane.bits, plane.signed, first, Content::Noise, 9)
                    .samples,
                separation: first,
                ..plane.clone()
            };
        }
    }
    let stages = [Stage::new(&collections)];
    if staged {
        part2 = part2.with_component_stages(&stages);
    }

    let bare: Vec<_> = planes
        .iter()
        .map(|plane| {
            GeneralEncodeComponent::new(plane.bits, plane.signed, &[], 0)
                .with_separation(plane.separation.0, plane.separation.1)
        })
        .collect();
    let bare = GeneralEncodeImage::new(area.size.0, area.size.1, &bare);
    let depths = component_depths(&bare, &part2).unwrap();
    if !staged {
        assert_eq!(depths, coded_bits);
    }
    if !reversible {
        let fine = numbers.among(&[-2_i8, 0, 3]);
        for ((plane, choice), depth) in planes.iter_mut().zip(&choices).zip(&depths) {
            plane.coding = Coding::Expounded(steps(numbers, &choice.request, *depth, fine));
        }
    }

    let mut options = options(2)
        .with_component_transform(transform)
        .with_progression(numbers.among(&PROGRESSIONS))
        .with_tile_parts(numbers.among(&TILE_PARTS));
    if numbers.one_in(2) {
        options = options.with_tile_size(12 + numbers.below(30), 12 + numbers.below(30));
    }
    let markers = GeneralEncodeMarkers::default()
        .with_part2(part2)
        .with_start_of_packet(numbers.one_in(2))
        .with_end_of_packet_header(numbers.one_in(2))
        .with_tile_part_lengths(numbers.one_in(2))
        .with_packet_lengths(numbers.one_in(2))
        .with_packet_headers(numbers.among(&[
            GeneralEncodePacketHeaders::BitStream,
            GeneralEncodePacketHeaders::MainHeader,
            GeneralEncodePacketHeaders::TilePartHeaders,
        ]))
        .with_quality_layers(numbers.among(&[Layers::One, Layers::Passes(&[2, 7, 255])]));
    let encode = |markers: &GeneralEncodeMarkers<'_>, regions: bool, threads| {
        let components: Vec<_> = planes
            .iter()
            .zip(&choices)
            .map(|(plane, choice)| {
                let [width, height] = area.sampled(plane.separation).map(length);
                let row = width * usize::from(plane.bits.div_ceil(8));
                let mut component =
                    GeneralEncodeComponent::new(plane.bits, plane.signed, &plane.samples, row)
                        .with_separation(plane.separation.0, plane.separation.1);
                if let Coding::Expounded(steps) = &plane.coding {
                    component = component
                        .with_quantization(GeneralEncodeQuantization::ScalarExpounded(steps));
                }
                if let Some(own) = &plane.own {
                    component = component.with_coding(own);
                }
                if choice.region && regions {
                    component = component.with_region(GeneralEncodeRegion::Rectangle {
                        x: 0,
                        y: height as u32 / 3,
                        width: width.div_ceil(2) as u32,
                        height: height.div_ceil(3) as u32,
                    });
                }
                component
            })
            .collect();
        let image = GeneralEncodeImage::new(area.size.0, area.size.1, &components)
            .with_origin(area.origin.0, area.origin.1);
        let control = GeneralEncodeControl::default().with_max_threads(threads);
        encode_with_control(&image, &options, markers, &control)
    };
    let named = || format!("seed {seed}: {area:?} {options:?} {markers:?}");
    // Only these can need more bit-planes than there are.
    let deep = depths.iter().any(|depth| *depth > 8);
    let codestream = match encode(&markers, false, 1) {
        Ok(codestream) => codestream,
        Err(
            Error::MagnitudeOverflow { .. }
            | Error::InvalidParameter {
                parameter: "guard_bits" | "quantization",
                ..
            },
        ) if deep => return None,
        Err(error) => panic!("{error}: {}", named()),
    };
    assert_eq!(encode(&markers, false, 3).as_ref(), Ok(&codestream));
    let found =
        decoded(area, &planes, &codestream).unwrap_or_else(|error| panic!("{error}: {}", named()));
    // With a region every magnitude bit-plane may be there twice.
    match encode(&markers, true, 2) {
        Ok(codestream) => {
            let with_region = decoded(area, &planes, &codestream).unwrap();
            assert!(with_region == found, "{}", named());
        }
        Err(Error::InvalidParameter {
            parameter: "region",
            ..
        }) => {}
        Err(Error::MagnitudeOverflow { .. }) if deep => {}
        Err(error) => panic!("{error}: {}", named()),
    }

    let coded: Vec<_> = planes
        .iter()
        .zip(&depths)
        .map(|(plane, depth)| Plane {
            bits: *depth,
            ..plane.clone()
        })
        .collect();
    let mut errors: Vec<_> = choices
        .iter()
        .zip(&coded)
        .map(|(choice, plane)| {
            // The decoder has up to 16 bits in `f32`; see `within_errors`.
            let arithmetic = if matches!(plane.coding, Coding::Reversible) {
                0.0
            } else {
                2_f64.powi(i32::from(plane.bits) - 20) * plane.reach
            };
            choice.request.error(area, plane, &options) + arithmetic
        })
        .collect();
    mix_errors(&mut errors, &coded, &options);
    if staged {
        let [first, second] = [errors[0], errors[count - 1]];
        errors[0] = cosine.abs() * first + sine.abs() * second + 1.0 / 64.0;
        errors[count - 1] = sine.abs() * first + cosine.abs() * second + 1.0 / 64.0;
    }
    for (index, (plane, found)) in planes.iter().zip(&found).enumerate() {
        // Codes are whole, so each is off by no more than this.
        let missed_codes = match errors[index] {
            0.0 => 0,
            error => (error + 0.5).floor() as i64,
        };
        let line = match choices[index].transform {
            Some(more) if more > 0 => Some(Line {
                bits: plane.bits,
                more,
            }),
            _ => None,
        };
        // A sign with a magnitude is compared as it is coded: next to the code of
        // zero is that of the lowest sample.
        let folded = |sample: &i64| match choices[index].transform {
            Some(0) if *sample < 0 => -(1 << (plane.bits - 1)) - 1 - sample,
            _ => *sample,
        };
        for (found, sample) in plane
            .values(found)
            .iter()
            .zip(&plane.values(&plane.samples))
        {
            let (found, sample) = (folded(found), folded(sample));
            let allowed = match &line {
                Some(line) => line.around(sample, missed_codes),
                None => sample - missed_codes..=sample + missed_codes,
            };
            assert!(
                allowed.contains(&found),
                "component {index} has {found} for {sample}, outside {allowed:?}: {}",
                named()
            );
        }
    }

    // A target of size, where errors can be weighed.
    let weighed = choices
        .iter()
        .all(|choice| choice.deadzones.is_empty() && choice.transform.is_none());
    let targets = [codestream.len() as u64 * 2 / 3];
    match encode(
        &markers.with_quality_layers(Layers::Bytes(&targets)),
        true,
        2,
    ) {
        Ok(codestream) => {
            assert!(weighed && codestream.len() as u64 <= targets[0]);
            // A reversible kernel may magnify what is left out.
            if !reversible {
                decoded(area, &planes, &codestream).unwrap();
            }
        }
        Err(Error::LayerTargetTooSmall { .. }) => assert!(weighed),
        Err(Error::MagnitudeOverflow { .. }) if deep => {}
        Err(Error::InvalidParameter { parameter, .. }) => {
            assert!(parameter == "quality_layers" && !weighed || parameter == "region");
        }
        Err(error) => panic!("{error}: {}", named()),
    }
    Some(used)
}
