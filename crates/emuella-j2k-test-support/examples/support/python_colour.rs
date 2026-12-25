//! ICC profiles of each kind that the tests of `emuella-j2k-icc` build, and what
//! that crate says of them.
//!
//! `colour.json` has `profiles`, each with the name of its file, the header's
//! fields, some colours of the device and the answers for them: of every
//! rendering intent, with and without black-point compensation, either the three
//! outputs or the exception that the binding should raise. `refused` has the
//! profiles whose header or table of tags is refused, and `damaged` the answers
//! for some profiles with one byte changed and with the end cut off.

use std::path::Path;

use emuella_j2k_icc::{
    ColourSpace, DeviceClass, Error, Pcs, PcsColour, Profile, RenderingIntent, Transform,
};
use serde_json::{Value, json};

use elements::{Parts, clut, curv, fixed, lut8, lut16, matrix, para, profile, words, xyz};

#[path = "../../../emuella-j2k-icc/tests/support/mod.rs"]
mod elements;

type Tags = Vec<(&'static [u8; 4], Vec<u8>)>;

const LINE: &[u16] = &[0, 0xFFFF];

const INTENTS: [(&str, RenderingIntent); 4] = [
    ("perceptual", RenderingIntent::Perceptual),
    (
        "media_relative_colorimetric",
        RenderingIntent::MediaRelativeColorimetric,
    ),
    ("saturation", RenderingIntent::Saturation),
    (
        "icc_absolute_colorimetric",
        RenderingIntent::IccAbsoluteColorimetric,
    ),
];

fn white() -> (&'static [u8; 4], Vec<u8>) {
    (b"wtpt", xyz([0.75, 0.8125, 0.5]))
}

fn version_2(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes[8..10].copy_from_slice(&[2, 0x40]);
    bytes
}

fn changed(mut bytes: Vec<u8>, at: usize, value: &[u8]) -> Vec<u8> {
    bytes[at..at + value.len()].copy_from_slice(value);
    bytes
}

/// Columns, with a component below 0 when `wide`, and three curves.
fn matrix_tags(wide: bool, curves: [Vec<u8>; 3]) -> Tags {
    let [red, green, blue] = curves;
    let low = if wide { -0.0625 } else { 0.0625 };
    vec![
        (b"rXYZ", xyz([0.5, 0.25, low])),
        (b"gXYZ", xyz([0.25, 0.625, 0.125])),
        (b"bXYZ", xyz([0.1875, low, 0.625])),
        (b"rTRC", red),
        (b"gTRC", green),
        (b"bTRC", blue),
        white(),
    ]
}

/// The codes of a table with two grid points in each of `inputs` dimensions, the
/// last of which varies fastest. Each channel takes light away, unlike the
/// others, and something is left where all are at their greatest.
fn grid<const N: usize>(inputs: usize, light: f64) -> Vec<u16> {
    (0..1_usize << inputs)
        .flat_map(|point| {
            std::array::from_fn::<u16, N, _>(|output| {
                let left = (0..inputs).fold(light, |left, channel| {
                    let share = match point >> (inputs - 1 - channel) & 1 {
                        0 => 1.0,
                        _ if channel % N == output => 0.375,
                        _ => 0.875,
                    };
                    left * share
                });
                (left * 65535.0) as u16
            })
        })
        .collect()
}

fn table_16<const N: usize>(inputs: usize, light: f64) -> Vec<u8> {
    let bent: &[u16] = &[0, 0x3000, 0xFFFF];
    let straight: &[u16] = &[0, 0x7FFF, 0xFFFF];
    let mut curves = vec![straight; inputs];
    curves[0] = bent;
    lut16(2, &curves, &grid::<N>(inputs, light), [LINE; N])
}

fn table_8<const N: usize>(inputs: usize, light: f64) -> Vec<u8> {
    let ramp = std::array::from_fn(|entry| entry as u8);
    let grid = grid::<N>(inputs, light);
    let grid = grid.iter().map(|code| (code >> 8) as u8);
    lut8(2, &vec![ramp; inputs], &grid.collect::<Vec<_>>(), [ramp; N])
}

fn parts<const N: usize>(inputs: usize, light: f64, with_matrix: bool) -> Parts {
    let grid = words(&grid::<N>(inputs, light)).collect::<Vec<_>>();
    let (before, after) = if N == 4 { (3, 4) } else { (3, inputs) };
    let mut parts = Parts {
        b: vec![para(0, &[1.5]); before],
        clut: clut(&vec![2; inputs], 2, &grid),
        a: vec![curv(&[0x0180]); after],
        ..Parts::default()
    };
    if with_matrix {
        parts.matrix = matrix([
            0.75, 0.125, 0.0, 0.0, 0.875, 0.0, 0.0625, 0.0, 0.5, 0.0, 0.0625, 0.125,
        ]);
        parts.m = vec![curv(&[]); 3];
    }
    parts
}

/// A profile of each kind, with its name.
fn profiles() -> Vec<(String, Vec<u8>)> {
    let mut profiles = Vec::new();
    let mut add = |name: String, bytes: Vec<u8>| {
        profiles.push((format!("{name}-v2"), version_2(bytes.clone())));
        profiles.push((name, bytes));
    };

    for (name, class, wide, curves) in [
        (
            "gamma",
            b"mntr",
            false,
            [curv(&[0x0200]), curv(&[]), curv(&[0x0180])],
        ),
        (
            "tables",
            b"scnr",
            false,
            [
                curv(&[4369, 0x7000, 0xFFFF]),
                curv(&[4369, 0xFFFF]),
                curv(&[0, 0x2000, 0x9000, 0xFFFF]),
            ],
        ),
        (
            "powers",
            b"scnr",
            true,
            [
                para(0, &[2.0]),
                para(1, &[2.0, 0.75, 0.25]),
                para(2, &[2.0, 0.75, 0.125, 0.0625]),
            ],
        ),
        (
            "functions",
            b"mntr",
            false,
            [
                para(3, &[2.0, 0.75, 0.25, 0.25, 0.25]),
                para(4, &[2.0, 0.75, 0.125, 0.25, 0.25, 0.0625, 0.0625]),
                curv(&[]),
            ],
        ),
    ] {
        let tags = matrix_tags(wide, curves);
        add(
            format!("matrix-{name}"),
            profile(class, b"RGB ", b"XYZ ", &tags),
        );
        add(
            format!("matrix-{name}-three-channels"),
            profile(class, b"3CLR", b"XYZ ", &tags),
        );
    }
    for (name, class, pcs) in [
        ("input-xyz", b"scnr", b"XYZ "),
        ("display-lab", b"mntr", b"Lab "),
        ("output-lab", b"prtr", b"Lab "),
    ] {
        let tags = [(b"kTRC", curv(&[4369, 0x8000, 0xFFFF])), white()];
        add(format!("grey-{name}"), profile(class, b"GRAY", pcs, &tags));
    }

    for (space, name, inputs) in [
        (b"GRAY", "grey", 1),
        (b"RGB ", "rgb", 3),
        (b"Lab ", "lab", 3),
        (b"YCbr", "ycbcr", 3),
        (b"CMYK", "cmyk", 4),
        (b"2CLR", "two", 2),
        (b"7CLR", "seven", 7),
        (b"FCLR", "fifteen", 15),
    ] {
        for (pcs, to) in [(b"XYZ ", "xyz"), (b"Lab ", "lab")] {
            let one = |kind: &str, table: Vec<u8>| {
                let class = if space == b"Lab " { b"spac" } else { b"prtr" };
                let tags = [
                    (b"A2B0", table.clone()),
                    // Black-point compensation reads the inks for black.
                    (b"B2A0", table_16::<4>(3, 1.0)),
                    white(),
                ];
                (
                    format!("{name}-{to}-{kind}"),
                    profile(class, space, pcs, &tags),
                )
            };
            // The greatest number of channels has a table of 200 kB: one is enough.
            let (name, bytes) = one("lut16", table_16::<3>(inputs, 0.75));
            add(name, bytes);
            if inputs == 15 {
                continue;
            }
            if pcs == b"Lab " {
                let (name, bytes) = one("lut8", table_8::<3>(inputs, 0.875));
                add(name, bytes);
            }
            let (name, bytes) = one("parts", parts::<3>(inputs, 0.5, false).element(inputs));
            add(name, bytes);
            let (name, bytes) = one("matrix", parts::<3>(inputs, 0.5, true).element(inputs));
            add(name, bytes);
        }
    }
    let only_curves = Parts {
        b: vec![curv(&[]); 3],
        ..Parts::default()
    };
    let tags = [(b"A2B0", only_curves.element(3))];
    let bytes = profile(b"spac", b"Lab ", b"Lab ", &tags);
    add("lab-curves".into(), bytes.clone());
    // 8.7 lets a ColorSpace profile leave the illuminant out.
    add("no-illuminant".into(), changed(bytes, 68, &[0; 12]));

    // A matrix that a version 2 table applies to XYZ data.
    let mut table = table_16::<3>(3, 0.75);
    for (index, entry) in [1.0, 0.0, 0.0, 0.25, 0.5, 0.0, 0.0, 0.0, 0.75]
        .into_iter()
        .enumerate()
    {
        table[12 + 4 * index..16 + 4 * index].copy_from_slice(&fixed(entry));
    }
    let tags = [(b"A2B0", table), white()];
    add("xyz-data".into(), profile(b"scnr", b"XYZ ", b"XYZ ", &tags));

    // A table for each intent, each lighter than the last, and what gives inks.
    let to_inks = [
        ("lut16", table_16::<4>(3, 1.0)),
        ("lut8", table_8::<4>(3, 1.0)),
        ("parts", parts::<4>(3, 1.0, false).to_cmyk()),
        ("matrix", parts::<4>(3, 1.0, true).to_cmyk()),
    ];
    for (name, to_inks) in to_inks {
        for (pcs, to) in [(b"XYZ ", "xyz"), (b"Lab ", "lab")] {
            let tags = [
                (b"A2B0", table_16::<3>(4, 0.5)),
                (b"A2B1", table_16::<3>(4, 0.625)),
                (b"A2B2", table_16::<3>(4, 0.75)),
                (b"B2A0", to_inks.clone()),
                white(),
            ];
            let bytes = profile(b"prtr", b"CMYK", pcs, &tags);
            add(format!("inks-{to}-{name}"), bytes);
        }
    }

    // Transforms that some intents, or some calls, are refused.
    let table = || table_16::<3>(3, 0.75);
    let floating = || vec![0; 12];
    for (name, tags) in [
        ("saturation-alone", vec![(b"A2B2", table())]),
        ("no-white-point", vec![(b"A2B0", table())]),
        ("floating-point-alone", vec![(b"D2B0", floating())]),
        (
            "floating-point-and-table",
            vec![(b"D2B0", floating()), (b"A2B0", table()), white()],
        ),
        ("two-channel-table", vec![(b"A2B0", table_16::<3>(2, 0.75))]),
        (
            "damaged-table",
            vec![(b"A2B0", table()[..60].to_vec()), white()],
        ),
        ("not-a-table", vec![(b"A2B0", xyz([0.5; 3]))]),
        (
            "damaged-white-point",
            vec![(b"A2B0", table()), (b"wtpt", xyz([-1.0, 1.0, 1.0]))],
        ),
        ("no-tags", vec![]),
    ] {
        add(name.into(), profile(b"mntr", b"RGB ", b"Lab ", &tags));
    }
    let tags = [(b"A2B0", table_8::<3>(3, 0.75))];
    add("lut8-xyz".into(), profile(b"mntr", b"RGB ", b"XYZ ", &tags));
    let tags = [(b"A2B0", table_16::<3>(4, 0.75))];
    add("no-inks".into(), profile(b"prtr", b"CMYK", b"XYZ ", &tags));
    let mut tags = matrix_tags(false, [curv(&[]), curv(&[]), curv(&[])]);
    tags.remove(4);
    add(
        "no-green-curve".into(),
        profile(b"mntr", b"RGB ", b"XYZ ", &tags),
    );

    // Every other field that a header can have.
    for space in [
        b"Luv ", b"Yxy ", b"HSV ", b"HLS ", b"CMY ", b"4CLR", b"9CLR", b"ACLR", b"ECLR",
    ] {
        let name = String::from_utf8_lossy(space);
        let name = format!("space-{}", name.trim().to_lowercase());
        let bytes = profile(b"scnr", space, b"XYZ ", &[]);
        add(name, bytes);
    }
    for (intent, _) in INTENTS.iter().enumerate() {
        let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &[]);
        let bytes = changed(bytes, 67, &[intent as u8]);
        add(format!("header-intent-{intent}"), bytes);
    }
    let bytes = profile(b"mntr", b"RGB ", b"XYZ ", &[]);
    profiles.push(("version-4-4-1".into(), changed(bytes, 9, &[0x41])));
    profiles
}

/// Profiles that are refused when they are read.
fn refused() -> Vec<Vec<u8>> {
    let valid = profile(b"mntr", b"RGB ", b"XYZ ", &[(b"wtpt", xyz([0.5; 3]))]);
    let mut refused = vec![
        vec![],
        vec![0; 128],
        [&valid[..], &[0; 4]].concat(),
        valid[..valid.len() - 4].to_vec(),
    ];
    for (at, value) in [
        (0, &[0xFF; 4][..]),
        (8, &[5]),
        (8, &[3]),
        (9, &[0xA0]),
        (12, b"link"),
        (12, b"abst"),
        (12, b"nmcl"),
        (12, b"none"),
        (16, b"1CLR"),
        (20, b"RGB "),
        (36, b"none"),
        (67, &[4]),
        (68, &[0; 12]),
        (127, &[1]),
        (128, &[0xFF; 4]),
        (136, &[0xFF; 4]),
        (140, &[0xFF; 4]),
    ] {
        refused.push(changed(valid.clone(), at, value));
    }
    refused
}

/// The exception, and the category of one that has it.
fn refusal(error: Error) -> Value {
    let exception = match error {
        Error::Truncated { .. } | Error::Malformed { .. } | Error::MissingTag { .. } => {
            "InvalidInputError"
        }
        Error::Unsupported { .. } => "UnsupportedError",
        _ => panic!("{error}"),
    };
    let feature = (exception == "UnsupportedError").then_some("color_model");
    json!({"exception": exception, "feature": feature, "message": error.to_string()})
}

fn header(profile: &Profile<'_>) -> Value {
    let header = profile.header();
    let space = match header.colour_space {
        ColourSpace::Xyz => "xyz",
        ColourSpace::Lab => "lab",
        ColourSpace::Luv => "luv",
        ColourSpace::YCbCr => "ycbcr",
        ColourSpace::Yxy => "yxy",
        ColourSpace::Rgb => "rgb",
        ColourSpace::Grey => "grayscale",
        ColourSpace::Hsv => "hsv",
        ColourSpace::Hls => "hls",
        ColourSpace::Cmyk => "cmyk",
        ColourSpace::Cmy => "cmy",
        ColourSpace::Colours(_) => "n_color",
        space => panic!("{space:?}"),
    };
    let class = match header.class {
        DeviceClass::Input => "input",
        DeviceClass::Display => "display",
        DeviceClass::Output => "output",
        DeviceClass::ColourSpace => "color_space",
        class => panic!("{class:?}"),
    };
    let intent = INTENTS
        .iter()
        .find(|(_, intent)| *intent == header.rendering_intent)
        .unwrap();
    let version = header.version;
    json!({
        "version": [version.major, version.minor, version.bug_fix],
        "device_class": class,
        "color_space": space,
        "channels": header.colour_space.channels(),
        "pcs": match header.pcs {
            Pcs::Xyz => "xyz",
            Pcs::Lab => "lab",
        },
        "rendering_intent": intent.0,
    })
}

fn transform<'a>(
    profile: &Profile<'a>,
    intent: RenderingIntent,
    compensated: bool,
) -> Result<Transform<'a>, Error> {
    if compensated {
        profile.transform_with_black_point_compensation(intent)
    } else {
        profile.transform(intent)
    }
}

/// Colours of `channels` numbers: the ends of the range, and others in no order.
fn colours(channels: usize) -> Vec<Vec<f64>> {
    let mut colours = vec![vec![0.0; channels], vec![1.0; channels]];
    colours.extend((1..8_usize).map(|colour| {
        (0..channels)
            .map(|channel| ((colour * 37 + channel * 53) % 101) as f64 / 100.0)
            .collect()
    }));
    colours
}

fn answers(name: &str, bytes: &[u8]) -> Value {
    let profile = Profile::parse(bytes).unwrap();
    let colours = colours(profile.header().colour_space.channels());
    let mut cases = Vec::new();
    for (intent_name, intent) in INTENTS {
        for compensated in [false, true] {
            let mut case = json!({
                "intent": intent_name,
                "black_point_compensation": compensated,
            });
            match transform(&profile, intent, compensated) {
                Ok(transform) => {
                    let given = colours
                        .iter()
                        .map(|colour| transform.evaluate(colour).unwrap())
                        .collect::<Vec<_>>();
                    let mut give = |output: &str, convert: fn(PcsColour) -> [f64; 3]| {
                        case[output] = given.iter().map(|colour| convert(*colour)).collect();
                    };
                    give("srgb", PcsColour::to_srgb);
                    give("linear_srgb", PcsColour::to_linear_srgb);
                    give("xyz", PcsColour::to_xyz);
                }
                Err(error) => case["error"] = refusal(error),
            }
            cases.push(case);
        }
    }
    json!({
        "file": format!("{name}.icc"),
        "info": header(&profile),
        "colors": colours,
        "cases": cases,
    })
}

/// What a profile that may be damaged gives for a colour within the range.
fn damaged_answer(bytes: &[u8], intent: RenderingIntent, compensated: bool) -> Value {
    let converted = Profile::parse(bytes).and_then(|profile| {
        let transform = transform(&profile, intent, compensated)?;
        let colour = colours(transform.inputs()).remove(2);
        Ok(transform.evaluate(&colour).unwrap().to_linear_srgb())
    });
    match converted {
        Ok(converted) => json!(converted),
        Err(error) => refusal(error),
    }
}

fn damaged(name: &str, bytes: &[u8]) -> Value {
    // Compensation reads what gives inks too.
    let (intent_name, intent) = INTENTS[1];
    let compensated = true;
    let answer = |bytes: &[u8]| damaged_answer(bytes, intent, compensated);
    let changes = (0..bytes.len())
        .flat_map(|at| [1_u8, 0x80, 0xFF].map(|bits| (at, bits)))
        .map(|(at, bits)| {
            let bytes = changed(bytes.to_vec(), at, &[bytes[at] ^ bits]);
            json!([at, bits, answer(&bytes)])
        })
        .collect::<Vec<_>>();
    // With the size that is left in the size field, so that the tags are read.
    let cut = (0..bytes.len())
        .map(|length| {
            let bytes = if length < 4 {
                bytes[..length].to_vec()
            } else {
                changed(bytes[..length].to_vec(), 0, &(length as u32).to_be_bytes())
            };
            answer(&bytes)
        })
        .collect::<Vec<_>>();
    json!({
        "file": format!("{name}.icc"),
        "colors": colours(15),
        "intent": intent_name,
        "black_point_compensation": compensated,
        "changes": changes,
        "cut": cut,
    })
}

pub fn write(destination: &Path) {
    let destination = destination.join("colour");
    std::fs::create_dir_all(&destination).unwrap();
    let mut found = Vec::new();
    let mut changed = Vec::new();
    for (name, bytes) in profiles() {
        std::fs::write(destination.join(format!("{name}.icc")), &bytes).unwrap();
        found.push(answers(&name, &bytes));
        if [
            "matrix-tables-v2",
            "matrix-functions",
            "grey-output-lab",
            "inks-lab-matrix",
            "inks-xyz-lut16-v2",
        ]
        .contains(&name.as_str())
        {
            changed.push(damaged(&name, &bytes));
        }
    }
    let refused = refused()
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            let file = format!("refused-{index}.icc");
            std::fs::write(destination.join(&file), bytes).unwrap();
            json!({"file": file, "error": refusal(Profile::parse(bytes).unwrap_err())})
        })
        .collect::<Vec<_>>();
    let answers = json!({"profiles": found, "refused": refused, "damaged": changed});
    std::fs::write(
        destination.join("colour.json"),
        serde_json::to_string(&answers).unwrap(),
    )
    .unwrap();
}
