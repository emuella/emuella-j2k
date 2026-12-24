//! Three kinds of expected value: colours worked from the operations with
//! decimal arithmetic outside this crate, the way from linear light to samples
//! as the text writes it, and what follows from an equation alone.

use super::*;
use alloc::string::ToString;

const RENDERED_PRIMARIES: [u16; 11] = [1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 22];
const RENDERED_TRANSFERS: [u16; 14] = [1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17];
const RENDERED_MATRICES: [u16; 14] = [0, 1, 4, 5, 6, 7, 8, 9, 10, 12, 13, 14, 16, 17];

fn unsigned(bits: u8) -> Channel {
    Channel {
        bits,
        signed: false,
        integer: true,
        maximum: ((1_u64 << bits) - 1) as f64,
    }
}

fn conversion(points: ColorCodePoints, bits: [u8; 3]) -> Conversion {
    let colour = Colour::new(points).unwrap();
    colour.conversion(bits.map(unsigned)).unwrap()
}

#[track_caller]
fn near(actual: [f64; 3], expected: [f64; 3], by: f64) {
    for (one, other) in actual.into_iter().zip(expected) {
        assert!((one - other).abs() <= by, "{actual:?} is not {expected:?}");
    }
}

#[track_caller]
fn refused_by<T>(result: Result<T>, message: &str) {
    let Err(error) = result else {
        panic!("not refused: {message}");
    };
    assert!(matches!(
        error,
        J2kError::Unsupported {
            feature: UnsupportedFeature::ColorModel,
            ..
        }
    ));
    assert!(error.to_string().contains(message), "{error}");
}

/// Samples of 8 bits, and red, green and blue of 255 steps. Each was worked
/// from the operations and Table 4 with 40 digits, from the operations of the
/// matrix solved for red, green and blue.
#[test]
fn worked_colours_come_from_their_samples() {
    for (values, full_range, samples, expected) in [
        (
            [1, 1, 1],
            false,
            [120, 90, 170],
            [202.4819, 120.0536, 56.6218],
        ),
        (
            [5, 6, 5],
            false,
            [120, 90, 170],
            [197.6010, 115.3691, 61.2014],
        ),
        (
            [6, 7, 7],
            false,
            [120, 110, 140],
            [153.1019, 133.0340, 99.6704],
        ),
        (
            [4, 4, 4],
            true,
            [120, 110, 140],
            [148.0589, 115.7106, 83.7450],
        ),
        (
            [9, 14, 9],
            false,
            [120, 110, 140],
            [166.4978, 126.2962, 91.6084],
        ),
        (
            [12, 13, 5],
            true,
            [120, 110, 140],
            [140.6960, 116.7305, 83.8803],
        ),
        (
            [5, 5, 0],
            true,
            [200, 120, 60],
            [191.4038, 97.6289, 37.1400],
        ),
        (
            [8, 8, 0],
            true,
            [200, 120, 60],
            [242.7957, 180.6577, 126.0940],
        ),
        (
            [9, 9, 0],
            false,
            [200, 120, 60],
            [223.4459, 57.0919, 26.3779],
        ),
        (
            [1, 10, 0],
            true,
            [200, 120, 60],
            [146.3436, 61.5402, 28.9508],
        ),
        (
            [10, 17, 0],
            true,
            [150, 140, 120],
            [171.0995, 118.1297, 106.3499],
        ),
        (
            [11, 17, 0],
            true,
            [200, 120, 60],
            [210.4527, 103.3248, 16.1727],
        ),
        (
            [22, 13, 0],
            true,
            [200, 120, 60],
            [201.4845, 120.8633, 59.2126],
        ),
        (
            [9, 14, 10],
            false,
            [120, 110, 140],
            [156.7181, 129.1258, 90.1686],
        ),
        (
            [9, 14, 10],
            false,
            [120, 140, 110],
            [48.7500, 146.1127, 155.3046],
        ),
        (
            [12, 1, 12],
            false,
            [120, 110, 140],
            [157.3798, 129.9151, 93.0825],
        ),
        (
            [12, 1, 13],
            false,
            [120, 110, 140],
            [150.0200, 131.4998, 91.3593],
        ),
        (
            [9, 14, 14],
            false,
            [120, 120, 136],
            [142.0010, 131.7348, 123.9902],
        ),
    ] {
        let [primaries, transfer, matrix] = values;
        let points = ColorCodePoints::new(primaries, transfer, matrix, full_range);
        let samples = samples.map(f64::from);
        let rgb = conversion(points, [8; 3]).convert(samples);
        near(rgb.map(|value| value * 255.0), expected, 1e-4);
    }
}

/// The way from linear light to samples, and from linear light to sRGB, by the
/// operations of the text, with nothing of the conversion that is tested.
mod reference {
    use super::*;

    type Pair = (f64, f64);

    /// Table 3, in thousandths but for the white.
    fn primaries(value: u16) -> ([(i32, i32); 3], Pair) {
        let d65 = (0.3127, 0.329);
        let c = (0.31, 0.316);
        match value {
            1 => ([(640, 330), (300, 600), (150, 60)], d65),
            4 => ([(670, 330), (210, 710), (140, 80)], c),
            5 => ([(640, 330), (290, 600), (150, 60)], d65),
            6 | 7 => ([(630, 340), (310, 595), (155, 70)], d65),
            8 => ([(681, 319), (243, 692), (145, 49)], c),
            9 => ([(708, 292), (170, 797), (131, 46)], d65),
            10 => ([(1000, 0), (0, 1000), (0, 0)], (1.0 / 3.0, 1.0 / 3.0)),
            11 => ([(680, 320), (265, 690), (150, 60)], (0.314, 0.351)),
            12 => ([(680, 320), (265, 690), (150, 60)], d65),
            22 => ([(630, 340), (295, 605), (155, 77)], d65),
            _ => unreachable!(),
        }
    }

    /// The solution of three equations by Gauss-Jordan elimination.
    fn solve(mut rows: [[f64; 4]; 3]) -> [f64; 3] {
        for at in 0..3 {
            let best = (at..3)
                .max_by(|&a, &b| rows[a][at].abs().total_cmp(&rows[b][at].abs()))
                .unwrap();
            rows.swap(at, best);
            let pivot = rows[at];
            for (index, row) in rows.iter_mut().enumerate() {
                if index != at {
                    let factor = row[at] / pivot[at];
                    for (value, by) in row.iter_mut().zip(pivot) {
                        *value -= factor * by;
                    }
                }
            }
        }
        [0, 1, 2].map(|at| rows[at][3] / rows[at][at])
    }

    fn white((x, y): Pair) -> [f64; 3] {
        [x / y, 1.0, (1.0 - x - y) / y]
    }

    /// The parts of X, Y and Z that red, green and blue of 1 have.
    fn colorants(value: u16) -> [[f64; 3]; 3] {
        let (points, neutral) = primaries(value);
        let points = points.map(|(x, y)| [x, y, 1000 - x - y].map(|part| f64::from(part) / 1000.0));
        let [red, green, blue] = points;
        let neutral = white(neutral);
        let amounts = solve([0, 1, 2].map(|at| [red[at], green[at], blue[at], neutral[at]]));
        [0, 1, 2].map(|colour| points[colour].map(|part| part * amounts[colour]))
    }

    fn mix(colorants: [[f64; 3]; 3], amounts: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|at| {
            (0..3)
                .map(|colour| colorants[colour][at] * amounts[colour])
                .sum()
        })
    }

    /// Operations 39 to 44, by the luminance of each colorant.
    fn constants(value: u16) -> Pair {
        let [red, _, blue] = colorants(value);
        (red[1], blue[1])
    }

    /// sRGB of 0 to 1 of linear light.
    pub(super) fn srgb(value: u16, light: [f64; 3]) -> [f64; 3] {
        let cones = |[x, y, z]: [f64; 3]| {
            [
                0.8951 * x + 0.2664 * y - 0.1614 * z,
                -0.7502 * x + 1.7135 * y + 0.0367 * z,
                0.0389 * x - 0.0685 * y + 1.0296 * z,
            ]
        };
        let from = cones(white(primaries(value).1));
        let to = cones(white(primaries(1).1));
        let seen = cones(mix(colorants(value), light));
        let shown = [0, 1, 2].map(|at| seen[at] / from[at] * to[at]);
        let of_red_green_blue = colorants(1).map(cones);
        let linear = solve([0, 1, 2].map(|at| {
            let [red, green, blue] = of_red_green_blue.map(|cones| cones[at]);
            [red, green, blue, shown[at]]
        }));
        linear.map(|light| {
            let light = light.clamp(0.0, 1.0);
            if light <= 0.003_130_8 {
                light * 12.92
            } else {
                1.055 * light.powf(1.0 / 2.4) - 0.055
            }
        })
    }

    /// Table 4 for light of 0 to 1. The constants are the roots of the
    /// conditions that its text states, here rounded to 15 places.
    pub(super) fn signal(value: u16, light: f64) -> f64 {
        let pieces = |slope: f64, alpha: f64, beta: f64, exponent: f64| {
            if light >= beta {
                alpha * light.powf(exponent) - (alpha - 1.0)
            } else {
                slope * light
            }
        };
        match value {
            1 | 6 | 11 | 12 | 14 | 15 => {
                pieces(4.5, 1.099_296_826_809_443, 0.018_053_968_510_807, 0.45)
            }
            4 => light.powf(1.0 / 2.2),
            5 => light.powf(1.0 / 2.8),
            7 => pieces(4.0, 1.111_572_195_921_731, 0.022_821_585_529_445, 0.45),
            8 => light,
            9 if light < 0.01 => 0.0,
            9 => 1.0 + light.log10() / 2.0,
            10 if light < 10.0_f64.sqrt() / 1000.0 => 0.0,
            10 => 1.0 + light.log10() / 2.5,
            13 => pieces(
                12.92,
                1.055_010_718_947_587,
                0.003_041_282_560_128,
                1.0 / 2.4,
            ),
            17 => (48.0 * light / 52.37).powf(1.0 / 2.6),
            _ => unreachable!(),
        }
    }

    /// Operations 27 to 38 without their rounding.
    fn samples(signals: [f64; 3], chroma: bool, full_range: bool, bits: [u8; 3]) -> [f64; 3] {
        [0, 1, 2].map(|at| {
            let chroma = chroma && at != 0;
            let steps = 2.0_f64.powi(i32::from(bits[at]));
            match (full_range, chroma) {
                (true, false) => (steps - 1.0) * signals[at],
                (true, true) => (steps - 1.0) * signals[at] + steps / 2.0,
                (false, false) => steps / 256.0 * (219.0 * signals[at] + 16.0),
                (false, true) => steps / 256.0 * (224.0 * signals[at] + 128.0),
            }
        })
    }

    /// Operations 48 to 53, and 58 to 61.
    fn ycgco([red, green, blue]: [i64; 3], lifted: bool, middle: i64) -> [f64; 3] {
        let values = if lifted {
            let orange = red - blue;
            let between = blue + (orange >> 1);
            let green_difference = green - between;
            let luma = between + (green_difference >> 1);
            [luma, green_difference + middle, orange + middle]
        } else {
            // All even, so that no operation rounds.
            [
                (red + 2 * green + blue) / 4,
                (2 * green - red - blue) / 4 + middle,
                (red - blue) / 2 + middle,
            ]
        };
        values.map(|value| value as f64)
    }

    /// The samples of `light`, and the light that they have, which differs
    /// where there are integers between them.
    pub(super) fn encoded(
        points: ColorCodePoints,
        light: [f64; 3],
        bits: [u8; 3],
    ) -> ([f64; 3], [f64; 3]) {
        let signal = |light| signal(points.transfer, light);
        let coded = light.map(signal);
        let [red, green, blue] = coded;
        let (kr, kb) = match points.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            5 | 6 => (0.299, 0.114),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            12 | 13 => constants(points.primaries),
            _ => (0.0, 0.0),
        };
        let signals = match points.matrix {
            0 => coded,
            1 | 4..=7 | 9 | 12 => {
                let luma = kr * red + (1.0 - kr - kb) * green + kb * blue;
                [
                    luma,
                    0.5 * (blue - luma) / (1.0 - kb),
                    0.5 * (red - luma) / (1.0 - kr),
                ]
            }
            10 | 13 => {
                let luma = signal(kr * light[0] + (1.0 - kr - kb) * light[1] + kb * light[2]);
                let difference = |colour: f64, constant: f64| {
                    let least = signal(1.0 - constant);
                    let greatest = 1.0 - signal(constant);
                    let by = colour - luma;
                    by / (2.0 * if by <= 0.0 { least } else { greatest })
                };
                [luma, difference(blue, kb), difference(red, kr)]
            }
            14 => {
                let part = |by: [f64; 3], of: [f64; 3]| {
                    (by[0] * of[0] + by[1] * of[1] + by[2] * of[2]) / 4096.0
                };
                let cones = [
                    part([1688.0, 2146.0, 262.0], light),
                    part([683.0, 2951.0, 462.0], light),
                    part([99.0, 309.0, 3688.0], light),
                ]
                .map(signal);
                [
                    0.5 * (cones[0] + cones[1]),
                    part([6610.0, -13613.0, 7003.0], cones),
                    part([17933.0, -17390.0, -543.0], cones),
                ]
            }
            matrix @ (8 | 16 | 17) => {
                let lifted = matrix != 8 || bits[1] != bits[0];
                let depth = match matrix {
                    8 => bits[0],
                    _ => bits[0] - (18 - matrix) as u8,
                };
                let whole = samples(coded, false, points.full_range, [depth; 3])
                    .map(|value| (value / 8.0) as i64 * 8);
                let middle = 1 << (bits[1] - 1);
                let step = samples([0.0; 3], false, points.full_range, [depth; 3])[0];
                let one = samples([1.0; 3], false, points.full_range, [depth; 3])[0];
                let rounded = whole.map(|value| (value as f64 - step) / (one - step));
                return (ycgco(whole, lifted, middle), rounded);
            }
            _ => unreachable!(),
        };
        (
            samples(signals, points.matrix != 0, points.full_range, bits),
            coded,
        )
    }
}

/// The light of 0 to 1 that has `signal`, by halving, and 0 for the signal 0,
/// which a logarithm gives to more than one.
fn light_of(transfer: u16, signal: f64) -> f64 {
    if signal <= 0.0 {
        return 0.0;
    }
    let (mut below, mut above) = (0.0, 1.5);
    for _ in 0..60 {
        let middle = f64::midpoint(below, above);
        if reference::signal(transfer, middle) < signal {
            below = middle;
        } else {
            above = middle;
        }
    }
    above
}

/// Light in the primaries, whose way through every row of the tables and the
/// range is written in [`reference`], comes back as the sRGB of the light.
#[test]
fn every_combination_undoes_the_operations_of_the_text() {
    for primaries in RENDERED_PRIMARIES {
        for transfer in RENDERED_TRANSFERS {
            for matrix in RENDERED_MATRICES {
                for full_range in [false, true] {
                    let points = ColorCodePoints::new(primaries, transfer, matrix, full_range);
                    undoes_the_operations(points);
                }
            }
        }
    }
}

fn undoes_the_operations(points: ColorCodePoints) {
    let logarithmic = matches!(points.transfer, 9 | 10);
    let depths = match points.matrix {
        0 => [[10; 3], [16; 3]],
        8 => [[16; 3], [12, 13, 13]],
        16 | 17 => [[12; 3], [16, 17, 17]],
        _ => [[8; 3], [10, 12, 9]],
    };
    // Equation J-8 rounds the constants of value 13, which are otherwise those
    // of sRGB, and signals of sRGB are not encoded again.
    let by = if (points.primaries, points.transfer) == (1, 13) {
        2e-5
    } else {
        1e-7
    };
    for bits in depths {
        let conversion = conversion(points, bits);
        for light in [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.18, 0.18, 0.18],
            [0.7, 0.2, 0.05],
            [0.02, 0.6, 0.3],
            [0.3, 0.015, 0.9],
            [0.002, 0.004, 0.001],
        ] {
            let mixed = matches!(points.matrix, 10 | 13 | 14);
            if logarithmic && mixed && light[2] < 0.01 {
                // A mean of the light has no signal, and says less than each.
                continue;
            }
            let (samples, signals) = reference::encoded(points, light, bits);
            // What is left of the light in whole numbers, and of too little for
            // a logarithm.
            let light = if matches!(points.matrix, 8 | 16 | 17) || logarithmic {
                signals.map(|signal| light_of(points.transfer, signal))
            } else {
                light
            };
            let expected = reference::srgb(points.primaries, light);
            let actual = conversion.convert(samples);
            for (one, other) in actual.into_iter().zip(expected) {
                assert!(
                    (one - other).abs() < by,
                    "{points:?} {bits:?} {light:?}: {actual:?} is not {expected:?}"
                );
            }
        }
    }
}

/// Both pieces of a function have one value and one slope where they meet,
/// which is how the text gives the constants.
#[test]
fn pieces_meet_with_one_value_and_slope() {
    for (transfer, alpha) in [
        (1, 1.099_296_826_809_443),
        (7, 1.111_572_195_921_731),
        (13, 1.055_010_718_947_587),
    ] {
        let Transfer::Pieces(pieces) = Transfer::new(transfer, true).unwrap() else {
            panic!("{transfer} has no pieces");
        };
        assert!((pieces.alpha() - alpha).abs() < 1e-14);
        let (start, slope) = (pieces.start, pieces.slope);
        assert!((pieces.signal(start) - slope * start).abs() < 1e-15);
        let above = pieces.alpha() * pieces.exponent * start.powf(pieces.exponent - 1.0);
        assert!((above - slope).abs() < 1e-12);
    }
}

/// Values 11 and 12 have signals below 0 and above 1, and so has 13 unless
/// the matrix is 0. The others have none.
#[test]
fn signals_beyond_black_and_white_are_those_of_the_function() {
    let light = |transfer, identity, signal| {
        let transfer: Transfer = Transfer::new(transfer, identity).unwrap();
        transfer.light(signal)
    };
    for transfer in [11, 13] {
        for signal in [0.03, 0.4, 1.3] {
            let above = light(transfer, false, signal);
            assert_eq!(light(transfer, false, -signal), -above);
            assert!(signal < 1.0 || above > 1.0);
        }
    }
    // Four times the light has four times the signal, below 0.
    for signal in [0.01, 0.1, 0.25] {
        let quarter = light(12, false, 4.0 * signal) / 4.0;
        assert!((light(12, false, -signal) + quarter).abs() < 1e-15);
    }
    assert!((light(12, false, -7.0) + 0.25).abs() < 1e-14);
    assert!((light(12, false, 7.0) - 1.33).abs() < 1e-14);
    for transfer in [1, 4, 5, 6, 7, 8, 9, 10, 14, 15, 13] {
        assert_eq!(light(transfer, true, -0.3), 0.0);
        assert!((light(transfer, true, 1.7) - 1.0).abs() < 1e-14);
    }
    assert_eq!(light(17, false, -0.3), 0.0);
    assert!((light(17, false, 1.7) - 52.37 / 48.0).abs() < 1e-14);
}

#[test]
fn the_code_points_of_srgb_are_srgb() {
    let points = ColorCodePoints::new(1, 13, 0, true);
    for bits in [1, 5, 8, 16, 38] {
        let conversion = conversion(points, [bits; 3]);
        let greatest = restricted_icc::maximum(bits);
        let samples = [0.0, greatest, (greatest / 3.0).floor()];
        assert_eq!(
            conversion.convert(samples),
            samples.map(|sample| sample / greatest)
        );
    }
    // Black and white are those of any primaries.
    for primaries in RENDERED_PRIMARIES {
        let points = ColorCodePoints::new(primaries, 8, 1, false);
        let conversion = conversion(points, [8; 3]);
        near(conversion.convert([235.0, 128.0, 128.0]), [1.0; 3], 1e-14);
        near(conversion.convert([16.0, 128.0, 128.0]), [0.0; 3], 1e-14);
    }
}

/// The operations of YCgCo clip what they make to the range of red, green and
/// blue, and round halves of an odd difference down.
#[test]
fn ycgco_is_undone_in_integers() {
    // Worked by hand: 100 - 28 is 72, and 72 -+ 20 with 100 + 28.
    assert_eq!(red_green_blue(100, [28, 20], false, 255), [92, 128, 52]);
    // -5 >> 1 is -3: 103, 98, then 7 >> 1 is 3: 100, 107.
    assert_eq!(red_green_blue(100, [-5, 7], true, 255), [107, 98, 100]);
    let points = ColorCodePoints::new(1, 13, 8, true);
    let clipped = conversion(points, [8; 3]).convert([250.0, 255.0, 128.0]);
    near(clipped, [123.0 / 255.0, 1.0, 123.0 / 255.0], 1e-15);
    // Of 10 bits of luma, two are not of red, green and blue.
    let points = ColorCodePoints::new(1, 13, 16, true);
    let lifted = conversion(points, [10; 3]).convert([100.0, 507.0, 519.0]);
    near(lifted, [107.0, 98.0, 100.0].map(|v| v / 255.0), 1e-15);
}

/// Operation 65 adds the difference to the blue that operation 64 has clipped.
#[test]
fn lifted_ycgco_takes_red_from_clipped_blue() {
    // Worked by hand. An orange of 40 over a luma of 10 has a blue of -10, so 0,
    // and a red of 40. One of -40 over 250 has a blue of 270, so 255, and a red
    // of 215.
    assert_eq!(red_green_blue(10, [0, 40], true, 255), [40, 10, 0]);
    assert_eq!(red_green_blue(250, [0, -40], true, 255), [215, 250, 255]);
    // The bits of luma and of the differences for 8 of red, green and blue.
    for (matrix, luma, chroma) in [(8, 8, 9), (16, 10, 10), (17, 9, 9)] {
        let middle = f64::from(1_u16 << (chroma - 1));
        let shown = |full_range, y, orange| {
            conversion(
                ColorCodePoints::new(1, 13, matrix, full_range),
                [luma, chroma, chroma],
            )
            .convert([y, middle, middle + orange])
        };
        let full = |values: [f64; 3]| values.map(|value| value / 255.0);
        near(shown(true, 10.0, 40.0), full([40.0, 10.0, 0.0]), 1e-15);
        near(
            shown(true, 250.0, -40.0),
            full([215.0, 250.0, 255.0]),
            1e-15,
        );
        // Of 16 to 235, 40 is 24 above black and 215 is 199 above it.
        near(shown(false, 10.0, 40.0), [24.0 / 219.0, 0.0, 0.0], 1e-15);
        near(shown(false, 250.0, -40.0), [199.0 / 219.0, 1.0, 1.0], 1e-15);
    }
}

/// Signed samples of a difference are about 0 (ISO/IEC 15444-2 M.11.7.2).
#[test]
fn signed_differences_have_no_offset() {
    for (matrix, full_range) in [(1, true), (1, false), (10, false), (8, true), (14, false)] {
        let points = ColorCodePoints::new(9, 1, matrix, full_range);
        let expected = conversion(points, [8; 3]).convert([120.0, 110.0, 140.0]);
        let signed = Channel {
            signed: true,
            maximum: 127.0,
            ..unsigned(8)
        };
        let colour = Colour::new(points).unwrap();
        let conversion = colour.conversion([unsigned(8), signed, signed]).unwrap();
        assert_eq!(conversion.convert([120.0, -18.0, 12.0]), expected);
    }
}

#[test]
fn every_other_value_is_refused_by_its_name() {
    for value in (0..=300).chain([0x0101, 0xff00, u16::MAX]) {
        let state = if value == 2 {
            "is unspecified"
        } else {
            "is reserved"
        };
        for (name, points, rendered, own) in [
            (
                "ColourPrimaries",
                ColorCodePoints::new(value, 0, 3, true),
                RENDERED_PRIMARIES.contains(&value),
                &[][..],
            ),
            (
                "TransferCharacteristics",
                ColorCodePoints::new(1, value, 3, true),
                RENDERED_TRANSFERS.contains(&value),
                &[(16, "(PQ)"), (18, "(HLG)")],
            ),
            (
                "MatrixCoefficients",
                ColorCodePoints::new(1, 1, value, true),
                RENDERED_MATRICES.contains(&value),
                &[(11, "(Y'D'ZD'X)"), (15, "(IPT-C2)")],
            ),
        ] {
            let own = own.iter().find(|(number, _)| *number == value);
            let defined = rendered || own.is_some() || value == 2;
            let [primaries, transfer, matrix] = [points.primaries, points.transfer, points.matrix]
                .map(|other| if other == value { other } else { 1 });
            let alone = ColorCodePoints::new(primaries, transfer, matrix, true);
            assert_eq!(alone.are_defined(), defined, "{alone:?}");
            let named = match own {
                Some((_, state)) => format!("{name} {value} {state}"),
                None => format!("{name} {value} {state}"),
            };
            match Colour::new(points) {
                Ok(_) => assert!(rendered, "{points:?}"),
                Err(error) => {
                    let error = error.to_string();
                    assert_eq!(error.contains(&named), !rendered, "{points:?}: {error}");
                    assert!(error.contains("decode the components"), "{error}");
                }
            }
        }
    }
}

#[test]
fn samples_that_the_operations_do_not_have_are_refused() {
    let result = |matrix, full_range, channels: [Channel; 3]| {
        let points = ColorCodePoints::new(1, 1, matrix, full_range);
        Colour::new(points).unwrap().conversion(channels)
    };
    let [seven, eight, nine, ten] = [7, 8, 9, 10].map(unsigned);
    let signed = Channel {
        signed: true,
        ..eight
    };
    let float = Channel {
        integer: false,
        ..eight
    };
    for (matrix, full_range, channels, message) in [
        (0, false, [seven; 3], "8 bits or more"),
        (1, false, [eight, eight, seven], "8 bits or more"),
        (0, false, [eight, eight, nine], "one bit depth for red"),
        (0, false, [signed; 3], "is signed"),
        (1, false, [signed, eight, eight], "is signed"),
        (0, false, [float; 3], "floating-point"),
        (1, true, [eight, float, eight], "floating-point"),
        (8, true, [float, eight, eight], "floating-point"),
        (8, true, [signed, eight, eight], "is signed"),
        (8, true, [eight, eight, nine], "one bit depth for both"),
        (8, true, [eight, ten, ten], "or of one bit more"),
        (8, true, [nine, eight, eight], "or of one bit more"),
        (16, false, [nine; 3], "8 bits or more"),
        (17, true, [unsigned(1); 3], "leave no bits"),
        (16, true, [unsigned(2); 3], "leave no bits"),
    ] {
        refused_by(result(matrix, full_range, channels), message);
    }
    for (matrix, full_range, channels) in [
        // A greatest value is enough for these.
        (0, true, [seven, eight, signed]),
        (0, true, [float; 3]),
        (1, true, [float, eight, nine]),
        (1, false, [ten, eight, nine]),
        (8, true, [eight, nine, nine]),
        (16, false, [ten; 3]),
        (17, false, [nine, eight, eight]),
    ] {
        assert!(result(matrix, full_range, channels).is_ok());
    }
}

/// Whatever the samples, a number of 0 to 1 is given.
#[test]
fn every_depth_gives_a_colour() {
    for matrix in RENDERED_MATRICES {
        for transfer in RENDERED_TRANSFERS {
            for (bits, full_range) in [(3, true), (10, false), (38, true), (38, false)] {
                let conversion = conversion(
                    ColorCodePoints::new(4, transfer, matrix, full_range),
                    [bits; 3],
                );
                let greatest = restricted_icc::maximum(bits);
                for corner in 0..8 {
                    let at = |channel: u8| f64::from(corner >> channel & 1) * greatest;
                    for value in conversion.convert([at(0), at(1), at(2)]) {
                        assert!((0.0..=1.0).contains(&value));
                    }
                }
            }
        }
    }
}

#[test]
fn seven_bytes_hold_the_code_points() {
    let points = ColorCodePoints::new(0x0102, 0x0304, 0x0506, true);
    assert_eq!(points.fields(), [1, 2, 3, 4, 5, 6, 0x80]);
    assert_eq!(ColorCodePoints::read(&points.fields()).unwrap(), points);
    // The last seven bits are reserved.
    let low = ColorCodePoints::read(&[1, 2, 3, 4, 5, 6, 0x7f]).unwrap();
    assert!(!low.full_range);
    let bytes = [0; 9].as_slice();
    for length in (0..9).filter(|&length| length != 7) {
        let error = ColorCodePoints::read(&bytes[..length]).unwrap_err();
        assert!(matches!(error, J2kError::InvalidInput { .. }));
    }
}
