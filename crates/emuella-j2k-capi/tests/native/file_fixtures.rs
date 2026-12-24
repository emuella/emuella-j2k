// A project-authored JPH file with everything that the operations on files need,
// written by the native fixture generator. `files.h` knows its metadata, and
// compares its rendering with the facade's.

/// Numbers of an ICC profile, as an element of type XYZ.
fn icc_xyz(value: [f64; 3]) -> Vec<u8> {
    let fixed = value.map(|value| ((value * 65536.0).round() as i32).to_be_bytes());
    [&b"XYZ \0\0\0\0"[..], &fixed.concat()].concat()
}

/// A display profile of `space`, with these elements and those that every
/// profile has (ICC.1:2022, 8.2).
fn icc_profile(space: &[u8; 4], own: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
    let white = icc_xyz([0.9642, 1.0, 0.8249]);
    let mut tags = own;
    tags.extend([
        (b"wtpt", white.clone()),
        (b"desc", b"desc\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()),
        (b"cprt", b"text\0\0\0\0none".to_vec()),
    ]);
    let mut profile = vec![0; 128];
    profile[8] = 2;
    profile[12..16].copy_from_slice(b"mntr");
    profile[16..20].copy_from_slice(space);
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    profile[68..80].copy_from_slice(&white[8..]);
    profile.extend((tags.len() as u32).to_be_bytes());
    let mut offset = 132 + 12 * tags.len();
    for (tag, element) in &tags {
        profile.extend(*tag);
        profile.extend((offset as u32).to_be_bytes());
        profile.extend((element.len() as u32).to_be_bytes());
        offset += element.len();
    }
    for (_, element) in &tags {
        profile.extend(element);
    }
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    profile
}

/// A tone curve that gives the light that its samples state.
fn icc_linear() -> Vec<u8> {
    b"curv\0\0\0\0\0\0\0\0".to_vec()
}

/// A matrix and tone-curve profile (ICC.1:2022, 8.4), which gives the first
/// channel less red than sRGB does.
pub fn described_icc_profile() -> Vec<u8> {
    icc_profile(
        b"RGB ",
        vec![
            (b"rTRC", icc_linear()),
            (b"gTRC", icc_linear()),
            (b"bTRC", icc_linear()),
            (b"rXYZ", icc_xyz([0.5, 0.25, 0.0])),
            (b"gXYZ", icc_xyz([0.25, 0.5, 0.125])),
            (b"bXYZ", icc_xyz([0.125, 0.125, 0.5])),
        ],
    )
}

/// A profile that is the grey of its samples, as light.
pub fn grey_icc_profile() -> Vec<u8> {
    icc_profile(b"GRAY", vec![(b"kTRC", icc_linear())])
}

/// The metadata of the described file, in file order.
pub const DESCRIBED_METADATA: [emuella_j2k::FileMetadata<'static>; 4] = [
    emuella_j2k::FileMetadata::Xml(b"<a/>"),
    emuella_j2k::FileMetadata::Uuid {
        id: [7; 16],
        data: b"seven",
    },
    emuella_j2k::FileMetadata::UuidInfo {
        ids: &[[7; 16], [9; 16]],
        url: "https://example.invalid/",
    },
    emuella_j2k::FileMetadata::IntellectualProperty(b"none"),
];

/// 24 by 20 samples of three 8-bit components in 8 by 8 tiles, coded by HTJ2K,
/// with `color`.
pub fn colored_file(
    format: emuella_j2k::FileFormat,
    color: emuella_j2k::FileColor<'_>,
) -> Vec<u8> {
    use emuella_j2k as j2k;
    let samples: Vec<u8> = (0..20_u32)
        .flat_map(|y| (0..24).flat_map(move |x| (0..3).map(move |c| (x, y, c))))
        .map(|(x, y, c)| (x * 11 + y * 5 + c * 83) as u8)
        .collect();
    let components: Vec<_> = (0..3)
        .map(|c| j2k::GeneralEncodeComponent::new(8, false, &samples[c..], 72).with_step_bytes(3))
        .collect();
    let mut options = j2k::GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_tile_size(8, 8);
    if format == j2k::FileFormat::Jph {
        options = options.with_block_coder(j2k::GeneralEncodeBlockCoder::HighThroughput(
            j2k::GeneralEncodeHtPasses::Cleanup,
        ));
    }
    j2k::encode_general_file(
        &j2k::GeneralEncodeImage::new(24, 20, &components),
        &options,
        &j2k::GeneralEncodeMarkers::default(),
        &j2k::GeneralEncodeControl::default(),
        &j2k::FileWriteOptions::new(format, color).with_metadata(&DESCRIBED_METADATA),
    )
    .unwrap()
}

/// A JPH file whose ICC profile only the caller's intent renders (METH 3).
pub fn described_file() -> Vec<u8> {
    let profile = described_icc_profile();
    colored_file(
        emuella_j2k::FileFormat::Jph,
        emuella_j2k::FileColor::AnyIccProfile(&profile),
    )
}

/// The facade's rendering of the described file, with the intent and black
/// point compensation that `files.h` asks for.
pub fn described_options() -> emuella_j2k::DecodeOptions {
    emuella_j2k::DecodeOptions::default()
        .with_target_layout(emuella_j2k::ComponentLayout::Planar)
        .with_any_icc_profile(Some(
            emuella_j2k::IccRenderingIntent::MediaRelativeColorimetric,
        ))
        .with_icc_black_point_compensation(true)
}
