//! `encode` as a user runs it, against what the codec writes for the same
//! picture and options.

mod common;

use common::{
    HEIGHT, HT, WIDTH, components, fail, folder, grey_profile, interleaved, names, pixmap, plane,
    planes, program, succeed,
};
use emuella_j2k_core::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FileColor,
    FileFormat, FileMetadata, FilePalette, FileWriteOptions, GeneralEncodeBlockCoder,
    GeneralEncodeCodeBlockStyle, GeneralEncodeComment, GeneralEncodeComponent,
    GeneralEncodeControl, GeneralEncodeFrameRate, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeRegion, GeneralEncodeStep, GeneralEncodeTileParts,
    GeneralEncodeVolume, GridResolution, ProgressionOrder, ResolutionInfo, SampleFormat,
    encode_general_file, encode_general_with,
};
use std::fs;
use std::path::Path;

fn pnm(magic: &str, maximum: u32, samples: &[u8]) -> Vec<u8> {
    let header = format!("{magic}\n{WIDTH} {HEIGHT}\n{maximum}\n");
    [header.as_bytes(), samples].concat()
}

fn pgx(samples: &[u8]) -> Vec<u8> {
    let header = format!("PG ML +8 {WIDTH} {HEIGHT}\n");
    [header.as_bytes(), samples].concat()
}

/// A folder with the picture `in.ppm`.
fn with_picture(name: &str) -> std::path::PathBuf {
    let folder = folder(name);
    let file = pnm("P6", 255, &interleaved(&planes()));
    fs::write(folder.join("in.ppm"), file).unwrap();
    folder
}

fn picture<'a>(components: &'a [GeneralEncodeComponent<'a>]) -> GeneralEncodeImage<'a> {
    GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, components)
}

fn raw(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Vec<u8> {
    encode_general_with(image, options, markers, &GeneralEncodeControl::default()).unwrap()
}

/// The options that a colour picture has without others.
fn rgb() -> GeneralEncodeOptions {
    GeneralEncodeOptions::default().with_component_transform(true)
}

/// Encode with `line`, and compare the file with `expected`.
fn check(folder: &Path, line: &str, expected: &[u8]) {
    let name = line.split_whitespace().next_back().unwrap();
    assert_eq!(succeed(folder, &format!("encode {line}")), "", "{line}");
    assert!(fs::read(folder.join(name)).unwrap() == expected, "{line}");
    fs::remove_file(folder.join(name)).unwrap();
}

#[test]
fn each_format_comes_back_from_the_file_that_it_makes() {
    let folder = with_picture("write-formats");
    fs::write(folder.join("in.pgm"), pnm("P5", 255, &plane(1))).unwrap();
    let deep = interleaved(&planes());
    let deep = deep.iter().flat_map(|low| [low & 15, *low]);
    let deep = pnm("P6", 4095, &deep.collect::<Vec<_>>());
    fs::write(folder.join("deep.ppm"), deep).unwrap();
    fs::write(folder.join("in.pgx"), pgx(&plane(2))).unwrap();
    succeed(&folder, "encode in.ppm start.jp2");
    succeed(&folder, "decode start.jp2 in.png");
    for (input, extra) in [
        ("in.ppm", ""),
        ("in.pgm", ""),
        ("in.png", ""),
        ("deep.ppm", ""),
        ("in.pgx", "--color grayscale"),
    ] {
        for output in ["a.jp2", "a.jph", "a.j2k", "a.jhc"] {
            let raw = output.ends_with("jhc") || output.ends_with("j2k");
            let extra = if raw { "" } else { extra };
            if raw && input == "in.png" {
                // Which would come back without its sRGB chunk.
                continue;
            }
            succeed(&folder, &format!("encode --force {input} {output} {extra}"));
            succeed(&folder, &format!("decode --force {output} back-{input}"));
            let read = |name: &str| fs::read(folder.join(name)).unwrap();
            assert!(
                read(input) == read(&format!("back-{input}")),
                "{input} {output}"
            );
        }
    }
}

#[test]
fn coding_options_reach_the_codec() {
    type Style = GeneralEncodeCodeBlockStyle;
    let folder = with_picture("write-coding");
    let planes = planes();
    let base = components(&planes);
    let none = GeneralEncodeMarkers::default();
    let step = |exponent, mantissa| GeneralEncodeStep::new(exponent, mantissa).unwrap();
    check(
        &folder,
        "in.ppm a.j2k",
        &raw(&picture(&base), &rgb(), &none),
    );
    check(
        &folder,
        "in.ppm a.jhc",
        &raw(&picture(&base), &rgb().with_block_coder(HT), &none),
    );
    check(
        &folder,
        "--levels 2 --code-block 32x16 --style bypass,causal --precincts 32x32,64x64,64x128 \
         --tile-size 32x16 --tile-origin 0,0 --tile-parts resolution --progression rpcl \
         --component-transform off in.ppm a.j2k",
        &raw(
            &picture(&base),
            &GeneralEncodeOptions::default()
                .with_decomposition_levels(2)
                .with_code_block_exponents(5, 4)
                .with_code_block_style(Style::BYPASS.with(Style::VERTICALLY_CAUSAL))
                .with_precinct_exponents({
                    let mut exponents = [(15, 15); 33];
                    exponents[..3].copy_from_slice(&[(5, 5), (6, 6), (6, 7)]);
                    exponents
                })
                .with_tile_size(32, 16)
                .with_tile_parts(GeneralEncodeTileParts::ByResolution)
                .with_progression(ProgressionOrder::Rpcl),
            &none,
        ),
    );
    // The step is half a sample value of the 8 bits at the finest of 5 levels.
    let derived = |step| {
        base.iter()
            .map(|each| each.with_quantization(GeneralEncodeQuantization::ScalarDerived(step)))
            .collect::<Vec<_>>()
    };
    check(
        &folder,
        "--step 0.5 in.ppm a.j2k",
        &raw(&picture(&derived(step(13, 0))), &rgb(), &none),
    );
    check(
        &folder,
        "--derived-step 12:7 --coder mixed --ht-passes refinement in.ppm a.jph",
        &encode_general_file(
            &picture(&derived(step(12, 7))),
            &rgb().with_block_coder(GeneralEncodeBlockCoder::Mixed(
                GeneralEncodeHtPasses::Refinement,
            )),
            &none,
            &GeneralEncodeControl::default(),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::Srgb),
        )
        .unwrap(),
    );

    // One component unlike the others, which have no transform then.
    let options = GeneralEncodeOptions::default().with_decomposition_levels(1);
    let own = options
        .coding()
        .with_decomposition_levels(0)
        .with_block_coder(HT);
    let steps = [step(9, 100)];
    let mut unlike = base.clone();
    unlike[1] = unlike[1]
        .with_quantization(GeneralEncodeQuantization::ScalarExpounded(&steps))
        .with_guard_bits(3)
        .with_coding(&own);
    check(
        &folder,
        "--levels 1 --component 1 --levels 0 --coder high-throughput --steps 9:100 \
         --guard-bits 3 in.ppm a.j2k",
        &raw(&picture(&unlike), &options, &none),
    );
}

#[test]
fn ht_passes_follow_the_component_that_uses_them() {
    let folder = with_picture("write-ht-passes");
    let planes = planes();
    let passes = GeneralEncodeHtPasses::Refinement;
    for (name, coder) in [
        (
            "high-throughput",
            GeneralEncodeBlockCoder::HighThroughput(passes),
        ),
        ("mixed", GeneralEncodeBlockCoder::Mixed(passes)),
    ] {
        let scope = format!("--component 1 --coder {name}");
        let error = fail(
            &folder,
            &format!(
                "encode --component-transform off --ht-passes refinement {scope} in.ppm a.j2k"
            ),
        );
        assert!(error.contains("--ht-passes after --component N"), "{error}");
        assert_eq!(names(&folder), ["in.ppm"]);
        let options = GeneralEncodeOptions::default();
        let own = options.coding().with_block_coder(coder);
        let mut components = components(&planes);
        components[1] = components[1].with_coding(&own);
        check(
            &folder,
            &format!("--component-transform off {scope} --ht-passes refinement in.ppm a.j2k"),
            &raw(
                &picture(&components),
                &options,
                &GeneralEncodeMarkers::default(),
            ),
        );
    }
}

#[test]
fn regions_of_interest_reach_the_codec() {
    let folder = with_picture("write-regions");
    let marked = |index: usize| index.is_multiple_of(7);
    let mask = (0..WIDTH * HEIGHT).map(|index| u8::from(marked(index)));
    let mask = mask.collect::<Vec<_>>();
    // In 16 bits, so that a reader of the first byte alone finds nothing.
    let deep = mask.iter().flat_map(|sample| [0, *sample]);
    let deep = pnm("P5", 65535, &deep.collect::<Vec<_>>());
    fs::write(folder.join("mask.pgm"), deep).unwrap();
    let planes = planes();
    let base = components(&planes);
    let none = GeneralEncodeMarkers::default();
    let rectangle = GeneralEncodeRegion::Rectangle {
        x: 3,
        y: 2,
        width: 9,
        height: 5,
    };
    let drawn = GeneralEncodeRegion::Mask {
        samples: &mask,
        stride_bytes: WIDTH,
    };
    let all = base.iter().map(|each| each.with_region(rectangle));
    let all = all.collect::<Vec<_>>();
    check(
        &folder,
        "--roi 3,2,9,5 in.ppm a.j2k",
        &raw(&picture(&all), &rgb(), &none),
    );
    let some = [
        base[0].with_region(drawn),
        base[1],
        base[2].with_region(rectangle),
    ];
    let layers = none.with_quality_layers(GeneralEncodeLayers::Bytes(&[900, u64::MAX]));
    check(
        &folder,
        "--bytes 900,all --roi-mask mask.pgm --component 1 --roi none \
         --component 2 --roi 3,2,9,5 in.ppm a.jhc",
        &raw(&picture(&some), &rgb().with_block_coder(HT), &layers),
    );
    // A mask is an input too.
    let error = fail(
        &folder,
        "encode --force --format j2k --roi-mask mask.pgm in.ppm mask.pgm",
    );
    assert!(error.contains("mask.pgm"), "{error}");
}

#[test]
fn layers_and_markers_reach_the_codec() {
    let folder = with_picture("write-markers");
    fs::write(folder.join("note"), [0, 1, 255]).unwrap();
    let planes = planes();
    let components = components(&planes);
    let none = GeneralEncodeMarkers::default();
    for (line, layers) in [
        (
            "--rate 0.5,2.25",
            GeneralEncodeLayers::MillibitsPerSample(&[500, 2250]),
        ),
        (
            "--bytes 700,all",
            GeneralEncodeLayers::Bytes(&[700, u64::MAX]),
        ),
        (
            "--psnr 30,35.5",
            GeneralEncodeLayers::PsnrMillidecibels(&[30_000, 35_500]),
        ),
        ("--passes 4,all", GeneralEncodeLayers::Passes(&[4, 255])),
    ] {
        check(
            &folder,
            &format!("{line} in.ppm a.j2k"),
            &raw(
                &picture(&components),
                &rgb(),
                &none.with_quality_layers(layers),
            ),
        );
    }
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Rlcp).with_resolutions(0, 2),
        GeneralEncodeVolume::new(ProgressionOrder::Lrcp),
    ];
    check(
        &folder,
        "--sop --eph --tlm --plt --comment one --comment-file note \
         --volume rlcp,resolutions=0-1 --volume lrcp in.ppm a.j2k",
        &raw(
            &picture(&components),
            &rgb(),
            &none
                .with_start_of_packet(true)
                .with_end_of_packet_header(true)
                .with_tile_part_lengths(true)
                .with_packet_lengths(true)
                .with_comments(&[
                    GeneralEncodeComment::Latin(b"one"),
                    GeneralEncodeComment::Binary(&[0, 1, 255]),
                ])
                .with_progression_volumes(&volumes),
        ),
    );
}

#[test]
fn components_of_unlike_sizes_have_their_place_on_the_grid() {
    let folder = folder("write-grid");
    let full = plane(0);
    // Every second column and row from an origin of 1,1 on: 20 by 12 again,
    // and one row and column of a grid that is one shorter.
    let half = plane(1)[..20 * 12].to_vec();
    fs::write(folder.join("y.pgx"), pgx(&full)).unwrap();
    for name in ["u.pgx", "v.pgx"] {
        let file = [b"PG LM +8 20 12\n", &half[..]].concat();
        fs::write(folder.join(name), file).unwrap();
    }
    let sub = GeneralEncodeComponent::new(8, false, &half, 20).with_separation(2, 2);
    let components = [
        GeneralEncodeComponent::new(8, false, &full, WIDTH),
        sub,
        sub,
    ];
    let none = GeneralEncodeMarkers::default();
    let options = GeneralEncodeOptions::default();
    let encoded = raw(&picture(&components), &options, &none);
    check(
        &folder,
        "--max-input-samples 1440 --separation 1x1,2x2,2x2 y.pgx u.pgx v.pgx a.j2k",
        &encoded,
    );
    for (limit, file, count) in [(1199, "u.pgx", 1200), (1439, "v.pgx", 1440)] {
        let error = fail(
            &folder,
            &format!("encode --max-input-samples {limit} y.pgx u.pgx v.pgx a.j2k"),
        );
        for expected in [
            file.to_owned(),
            format!("{count} samples"),
            format!("more than {limit}"),
            "--max-input-samples".to_owned(),
        ] {
            assert!(error.contains(&expected), "{error}");
        }
        assert!(!folder.join("a.j2k").exists());
    }
    check(
        &folder,
        "--separation 1x1,2x2,2x2 y.pgx u.pgx v.pgx a.j2k",
        &encoded,
    );
    check(
        &folder,
        "--separation 1x1,2x2,2x2 --image-size 40x24 y.pgx u.pgx v.pgx a.j2k",
        &encoded,
    );
    check(
        &folder,
        "--separation 1x1,2x2,2x2 --origin 1,1 y.pgx u.pgx v.pgx a.j2k",
        &raw(&picture(&components).with_origin(1, 1), &options, &none),
    );
    for (line, message) in [
        ("--separation 1x1,2x2 y.pgx u.pgx v.pgx", "2 values for 3"),
        ("--separation 1x0,2x2,2x2 y.pgx u.pgx v.pgx", "1 to 255"),
        ("y.pgx u.pgx v.pgx", "component 1 has 20x12 samples"),
        (
            "--separation 1x1,2x2,2x2 --image-size 41x24 y.pgx u.pgx v.pgx",
            "component 0 has 40x24 samples",
        ),
        ("--separation 2x2 u.pgx", "--image-size is needed"),
    ] {
        let error = fail(&folder, &format!("encode {line} a.j2k"));
        assert!(error.contains(message), "{line}: {error}");
    }
    assert_eq!(names(&folder), ["u.pgx", "v.pgx", "y.pgx"]);
}

/// A PNG file of the picture's size.
fn png(
    color: png::ColorType,
    samples: &[u8],
    set: impl FnOnce(&mut png::Encoder<'_, &mut Vec<u8>>),
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, WIDTH as u32, HEIGHT as u32);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    set(&mut encoder);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(samples).unwrap();
    writer.finish().unwrap();
    out
}

#[test]
fn a_file_is_described() {
    let folder = with_picture("write-description");
    for (name, contents) in [
        ("x.xml", &b"<a/>"[..]),
        ("data", &[7, 8]),
        ("rights", b"<rights/>"),
    ] {
        fs::write(folder.join(name), contents).unwrap();
    }
    let planes = planes();
    let components = components(&planes);
    let id = std::array::from_fn(|index| index as u8);
    let base = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);
    let encode = |options: &GeneralEncodeOptions, write: &FileWriteOptions<'_>| {
        encode_general_file(
            &picture(&components),
            options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            write,
        )
        .unwrap()
    };
    check(
        &folder,
        "--uuid 00010203-0405-0607-0809-0a0b0c0d0e0f=data --xml x.xml \
         --uuid-info 000102030405060708090a0b0c0d0e0f=http://example.org/?a=b \
         --intellectual-property rights --capture-resolution 300dpi \
         --display-resolution 1/2,3e4 in.ppm a.jp2",
        &encode(
            &rgb(),
            &base
                .with_metadata(&[
                    FileMetadata::Uuid { id, data: &[7, 8] },
                    FileMetadata::Xml(b"<a/>"),
                    FileMetadata::UuidInfo {
                        ids: &[id],
                        url: "http://example.org/?a=b",
                    },
                    FileMetadata::IntellectualProperty(b"<rights/>"),
                ])
                .with_resolution(ResolutionInfo::new(
                    Some(GridResolution::new((300, 254, 4), (300, 254, 4))),
                    Some(GridResolution::new((3, 1, 4), (1, 2, 0))),
                )),
        ),
    );
    // The luminance and chrominance of sYCC are not transformed again.
    let plain = GeneralEncodeOptions::default();
    check(
        &folder,
        "--color sycc in.ppm a.jp2",
        &encode(
            &plain,
            &FileWriteOptions::new(FileFormat::Jp2, FileColor::Sycc),
        ),
    );
    check(
        &folder,
        "--color unspecified in.ppm a.jph",
        &encode(
            &plain.with_block_coder(HT),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::Unspecified),
        ),
    );
    // Nor are blue, green and red.
    check(
        &folder,
        "--channels 0=color:3,1=color:2,2=color:1 in.ppm a.jp2",
        &encode(
            &plain,
            &base.with_channels(&[
                FileChannelDefinition::color(0, 3),
                FileChannelDefinition::color(1, 2),
                FileChannelDefinition::color(2, 1),
            ]),
        ),
    );
    // Components that no file calls colours are what --color says.
    for (name, plane) in ["r", "g", "b"].iter().zip(&planes) {
        fs::write(folder.join(format!("{name}.pgx")), pgx(plane)).unwrap();
    }
    check(
        &folder,
        "--color srgb r.pgx g.pgx b.pgx a.jp2",
        &encode(&rgb(), &base),
    );
    check(
        &folder,
        "--color grayscale --channels 0=color:1,1=opacity,2=unspecified r.pgx g.pgx b.pgx a.jp2",
        &encode(
            &plain,
            &FileWriteOptions::new(FileFormat::Jp2, FileColor::Grayscale).with_channels(&[
                FileChannelDefinition::color(0, 1),
                FileChannelDefinition::opacity(1),
                FileChannelDefinition::new(
                    2,
                    FileChannelKind::Unspecified,
                    FileChannelAssociation::None,
                ),
            ]),
        ),
    );
    let error = fail(&folder, "encode r.pgx a.jp2");
    assert!(error.contains("choose a --color"), "{error}");
}

/// A greyscale PNG file with an ICC profile.
fn with_profile(profile: &[u8], samples: &[u8]) -> Vec<u8> {
    let mut info = png::Info::with_size(WIDTH as u32, HEIGHT as u32);
    info.color_type = png::ColorType::Grayscale;
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = Some(profile.into());
    let mut out = Vec::new();
    let encoder = png::Encoder::with_info(&mut out, info).unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(samples).unwrap();
    writer.finish().unwrap();
    out
}

#[test]
fn opacity_palettes_and_profiles_of_a_png_are_kept() {
    let folder = folder("write-png");
    let write = |name: &str, file: Vec<u8>| fs::write(folder.join(name), file).unwrap();
    let mut planes = planes().to_vec();
    planes.push(plane(3));
    let four = components(&planes);
    let encode = |image: &[GeneralEncodeComponent<'_>],
                  options: &GeneralEncodeOptions,
                  file: &FileWriteOptions<'_>| {
        encode_general_file(
            &picture(image),
            options,
            &GeneralEncodeMarkers::default(),
            &GeneralEncodeControl::default(),
            file,
        )
        .unwrap()
    };
    let plain = GeneralEncodeOptions::default();
    let srgb = FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb);

    write(
        "rgba.png",
        png(png::ColorType::Rgba, &interleaved(&planes), |_| {}),
    );
    let channels = [
        FileChannelDefinition::color(0, 1),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 3),
        FileChannelDefinition::opacity(3),
    ];
    check(
        &folder,
        "rgba.png a.jp2",
        &encode(&four, &rgb(), &srgb.with_channels(&channels)),
    );
    succeed(&folder, "encode rgba.png a.jph --color unspecified");
    fs::remove_file(folder.join("a.jph")).unwrap();

    let indices = plane(0).iter().map(|value| value % 2).collect::<Vec<_>>();
    let entries = [10, 20, 30, 40, 50, 60];
    write(
        "palette.png",
        png(png::ColorType::Indexed, &indices, |encoder| {
            encoder.set_palette(entries.to_vec());
            encoder.set_trns(vec![99]);
        }),
    );
    let columns = [SampleFormat::new(8, false).unwrap(); 4];
    let mapping = [0, 1, 2, 3].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let index = GeneralEncodeComponent::new(8, false, &indices, WIDTH);
    check(
        &folder,
        "--palette keep palette.png a.jp2",
        &encode(
            &[index],
            &plain,
            &srgb
                .with_palette(FilePalette::new(
                    &columns,
                    &[10, 20, 30, 99, 40, 50, 60, 255],
                    &mapping,
                ))
                .with_channels(&channels),
        ),
    );
    succeed(&folder, "encode palette.png a.jp2");
    succeed(&folder, "decode a.jp2 a.ppm --components 0,1,2");
    let expanded = indices
        .iter()
        .flat_map(|at| &entries[usize::from(*at) * 3..][..3]);
    assert_eq!(
        pixmap(&folder.join("a.ppm"), "P6", WIDTH as u32, HEIGHT as u32),
        expanded.copied().collect::<Vec<_>>()
    );
    for name in ["a.jp2", "a.ppm"] {
        fs::remove_file(folder.join(name)).unwrap();
    }

    let profile = grey_profile();
    write("grey.icc", profile.clone());
    write(
        "grey.png",
        png(png::ColorType::Grayscale, &planes[0], |_| {}),
    );
    write("profile.png", with_profile(&profile, &planes[0]));
    let restricted =
        FileWriteOptions::new(FileFormat::Jp2, FileColor::RestrictedIccProfile(&profile));
    check(
        &folder,
        "--icc-profile grey.icc grey.png a.jp2",
        &encode(&four[..1], &plain, &restricted),
    );
    check(
        &folder,
        "profile.png a.jp2",
        &encode(&four[..1], &plain, &restricted),
    );
    write("bad.png", with_profile(b"no profile", &planes[0]));
    let error = fail(&folder, "encode bad.png a.jp2");
    assert!(error.contains("--color grayscale"), "{error}");
    succeed(&folder, "encode bad.png a.jp2 --color grayscale");
    fs::remove_file(folder.join("a.jp2")).unwrap();
    check(
        &folder,
        "--icc-profile grey.icc --color any-icc grey.png a.jph",
        &encode(
            &four[..1],
            &plain.with_block_coder(HT),
            &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&profile)),
        ),
    );
}

#[test]
fn cinema_profiles_are_kept_to() {
    let folder = folder("write-cinema");
    let planes = planes();
    let deep = planes
        .iter()
        .map(|plane| plane.iter().flat_map(|low| [low & 15, *low]).collect())
        .collect::<Vec<Vec<u8>>>();
    let samples = (0..WIDTH * HEIGHT).flat_map(|at| {
        deep.iter()
            .flat_map(move |plane| [plane[2 * at], plane[2 * at + 1]])
    });
    fs::write(
        folder.join("in.ppm"),
        pnm("P6", 4095, &samples.collect::<Vec<_>>()),
    )
    .unwrap();
    let components = deep
        .iter()
        .map(|plane| {
            GeneralEncodeComponent::new(12, false, plane, 2 * WIDTH)
                .with_big_endian(true)
                .with_quantization(GeneralEncodeQuantization::ScalarDerived(
                    GeneralEncodeStep::derived_for_size(0.5, 12, 5).unwrap(),
                ))
        })
        .collect::<Vec<_>>();
    let options = rgb()
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents({
            let mut exponents = [(15, 15); 33];
            exponents[..6].copy_from_slice(&[(7, 7), (8, 8), (8, 8), (8, 8), (8, 8), (8, 8)]);
            exponents
        })
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent);
    let volumes = [
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_resolutions(0, 5),
        GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_resolutions(5, 6),
    ];
    let markers = GeneralEncodeMarkers::default()
        .with_tile_part_lengths(true)
        .with_quality_layers(GeneralEncodeLayers::Bytes(&[u64::MAX]));
    let common = "--step 0.5 --code-block 32x32 \
        --precincts 128x128,256x256,256x256,256x256,256x256,256x256 --progression cprl \
        --tile-parts component --tlm --bytes all in.ppm a.j2k";
    check(
        &folder,
        &format!("--profile cinema2k --frame-rate 24 {common}"),
        &raw(
            &picture(&components),
            &options.with_profile(GeneralEncodeProfile::Cinema2k(GeneralEncodeFrameRate::new(
                24, 1,
            ))),
            &markers,
        ),
    );
    check(
        &folder,
        &format!(
            "--profile cinema4k --frame-rate 24000/1001 --volume cprl,resolutions=0-4 \
             --volume cprl,resolutions=5 {common}"
        ),
        &raw(
            &picture(&components),
            &options.with_profile(GeneralEncodeProfile::Cinema4k(GeneralEncodeFrameRate::new(
                24000, 1001,
            ))),
            &markers.with_progression_volumes(&volumes),
        ),
    );
}

#[test]
fn a_refused_request_leaves_no_file() {
    let folder = with_picture("write-refusals");
    fs::write(folder.join("short.ppm"), b"P6 2 2 255\n12345").unwrap();
    fs::write(folder.join("not.icc"), b"not a profile").unwrap();
    fs::write(folder.join("small.pgm"), b"P5 2 1 255\n\0\x01").unwrap();
    let before = names(&folder);
    for (line, message) in [
        ("in.ppm", "one INPUT or more"),
        ("in.ppm a.xyz", "choose a --format"),
        ("missing.ppm a.j2k", "missing.ppm"),
        ("short.ppm a.j2k", "cannot read short.ppm"),
        ("in.ppm in.ppm a.j2k", "not a PGX file"),
        ("in.ppm a.j2k --max-input-samples 2879", "2880 samples"),
        ("in.ppm a.j2k --component 3 --levels 1", "components 0 to 2"),
        ("in.ppm a.j2k --levels 33", "cannot encode a.j2k"),
        ("in.ppm a.j2k --max-output-bytes 100", "limit"),
        ("in.ppm a.j2k --max-working-bytes 100", "limit"),
        ("in.ppm a.j2k --bytes 10", "cannot encode a.j2k"),
        (
            "in.ppm a.jp2 --coder high-throughput",
            "cannot encode a.jp2",
        ),
        ("in.ppm a.jp2 --color unspecified", "cannot encode a.jp2"),
        ("in.ppm a.jp2 --color icc", "--icc-profile"),
        ("in.ppm a.jp2 --icc-profile not.icc", "cannot encode a.jp2"),
        ("in.ppm a.jp2 --xml missing.xml", "missing.xml"),
        ("in.ppm a.j2k --comment-file missing", "missing"),
        ("in.ppm a.j2k --ht-passes cleanup", "--ht-passes"),
        ("in.ppm no/a.j2k", "cannot write no/a.j2k"),
        ("in.ppm a.j2k --roi 39,0,2,1", "out of the component"),
        ("in.ppm a.j2k --roi-mask missing.pgm", "missing.pgm"),
        ("in.ppm a.j2k --roi-mask in.ppm", "a mask has one component"),
        ("in.ppm a.j2k --roi-mask small.pgm", "has 2x1 samples"),
        (
            "in.ppm a.j2k --component-transform on --component 1 --step 1",
            "cannot encode a.j2k",
        ),
    ] {
        let error = fail(&folder, &format!("encode {line}"));
        assert!(error.contains(message), "{line}: {error}");
        assert_eq!(names(&folder), before, "{line}");
    }
}

#[test]
fn no_file_is_replaced_without_being_told_to() {
    let folder = with_picture("write-force");
    fs::write(folder.join("x.xml"), b"<a/>").unwrap();
    fs::write(folder.join("a.jp2"), b"before").unwrap();
    let error = fail(&folder, "encode in.ppm a.jp2");
    assert!(error.contains("exists"), "{error}");
    // Not the picture, nor what goes in the file with it.
    for line in [
        "encode --force --format jp2 in.ppm in.ppm",
        "encode --force --format jp2 --xml x.xml in.ppm x.xml",
        "encode --force --format j2k --comment-file x.xml in.ppm ./x.xml",
    ] {
        let error = fail(&folder, line);
        assert!(error.contains("is the input"), "{error}");
    }
    assert_eq!(fs::read(folder.join("a.jp2")).unwrap(), b"before");
    assert_eq!(fs::read(folder.join("x.xml")).unwrap(), b"<a/>");
    succeed(&folder, "encode --force in.ppm a.jp2");
    assert!(fs::read(folder.join("a.jp2")).unwrap().len() > 100);
    assert_eq!(names(&folder), ["a.jp2", "in.ppm", "x.xml"]);
}

#[test]
fn a_damaged_picture_is_refused_whole() {
    let folder = folder("write-damaged");
    let whole = png(png::ColorType::Grayscale, &plane(0), |_| {});
    for length in [0, 7, 8, 20, 40, whole.len() / 2, whole.len() - 1] {
        fs::write(folder.join("in"), &whole[..length]).unwrap();
        let output = program(&folder, "encode in a.j2k");
        assert_eq!(output.status.code(), Some(2), "{length}");
        assert_eq!(names(&folder), ["in"], "{length}");
    }
}
