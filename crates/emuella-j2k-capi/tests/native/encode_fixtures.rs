// Project-authored images and the bytes that the Rust facade encodes them to,
// written by the native fixture generator. The native tests in `encode.h`
// describe the same images to the C ABI, by the same names and in the same
// order, and compare the bytes.

/// The sample of component `c` at column `x` and row `y`, before it is cut to
/// its precision. `encode_sample` in `encode.h` is the same.
fn encode_sample(c: u32, x: u32, y: u32) -> u32 {
    x * 7 + y * 13 + c * 29 + (x * y) % 17
}

/// An encoded codestream or file and the name that both languages know it by.
pub struct EncodeFixture {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// 37 by 29 samples of 8 bits, encoded with every default.
fn encode_gray() -> Vec<u8> {
    let samples: Vec<u8> = (0..29)
        .flat_map(|y| (0..37).map(move |x| encode_sample(0, x, y) as u8))
        .collect();
    let components = [emuella_j2k::GeneralEncodeComponent::new(8, false, &samples, 37)];
    emuella_j2k::encode_general(
        &emuella_j2k::GeneralEncodeImage::new(37, 29, &components),
        &emuella_j2k::GeneralEncodeOptions::default(),
    )
    .unwrap()
}

/// 40 by 32 interleaved RGBA samples in a tiled and layered JP2 file with
/// markers, resolutions and metadata.
fn encode_rgba() -> Vec<u8> {
    use emuella_j2k as j2k;
    let stride = 4 * 40 + 5;
    let mut samples = vec![0xa5; stride * 32];
    for (y, row) in samples.chunks_mut(stride).enumerate() {
        for (at, sample) in row[..160].iter_mut().enumerate() {
            *sample = encode_sample(at as u32 % 4, at as u32 / 4, y as u32) as u8;
        }
    }
    let components: Vec<_> = (0..4)
        .map(|c| {
            j2k::GeneralEncodeComponent::new(8, false, &samples[c..], stride).with_step_bytes(4)
        })
        .collect();
    let options = j2k::GeneralEncodeOptions::default()
        .with_decomposition_levels(2)
        .with_code_block_exponents(4, 5)
        .with_code_block_style(
            j2k::GeneralEncodeCodeBlockStyle::BYPASS
                .with(j2k::GeneralEncodeCodeBlockStyle::SEGMENTATION_SYMBOLS),
        )
        .with_tile_size(24, 20)
        .with_progression(j2k::ProgressionOrder::Rpcl)
        .with_component_transform(true)
        .with_tile_parts(j2k::GeneralEncodeTileParts::ByResolution);
    let volumes = [
        j2k::GeneralEncodeVolume::new(j2k::ProgressionOrder::Rlcp).with_resolutions(0, 2),
        j2k::GeneralEncodeVolume::new(j2k::ProgressionOrder::Rpcl),
    ];
    let tiles = [j2k::GeneralEncodeTileProgression::new(1, &volumes)];
    let comments = [
        j2k::GeneralEncodeComment::Latin(b"C and C++"),
        j2k::GeneralEncodeComment::Binary(&[0, 1, 2]),
    ];
    let markers = j2k::GeneralEncodeMarkers::default()
        .with_tile_progressions(&tiles)
        .with_comments(&comments)
        .with_quality_layers(j2k::GeneralEncodeLayers::Passes(&[4, 5, 200]))
        .with_start_of_packet(true)
        .with_end_of_packet_header(true)
        .with_tile_part_lengths(true)
        .with_packet_lengths(true);
    let formats = [j2k::SampleFormat::U8; 4];
    let channels = [
        j2k::FileChannelDefinition::color(0, 1),
        j2k::FileChannelDefinition::color(1, 2),
        j2k::FileChannelDefinition::color(2, 3),
        j2k::FileChannelDefinition::new(
            3,
            j2k::FileChannelKind::Opacity,
            j2k::FileChannelAssociation::Image,
        ),
    ];
    let metadata = [
        j2k::FileMetadata::Xml(b"<a/>"),
        j2k::FileMetadata::Uuid {
            id: [7; 16],
            data: b"seven",
        },
        j2k::FileMetadata::UuidInfo {
            ids: &[[7; 16], [9; 16]],
            url: "https://example.invalid/",
        },
        j2k::FileMetadata::IntellectualProperty(b"none"),
    ];
    let file = j2k::FileWriteOptions::new(j2k::FileFormat::Jp2, j2k::FileColor::Srgb)
        .with_header(j2k::FileImageHeader::new(40, 32, &formats))
        .with_channels(&channels)
        .with_metadata(&metadata)
        .with_resolution(j2k::ResolutionInfo::new(
            Some(j2k::GridResolution::new((300, 254, 4), (600, 254, 4))),
            Some(j2k::GridResolution::new((72, 1, -1), (96, 1, 2))),
        ));
    j2k::encode_general_file(
        &j2k::GeneralEncodeImage::new(40, 32, &components),
        &options,
        &markers,
        &j2k::GeneralEncodeControl::default().with_max_threads(2),
        &file,
    )
    .unwrap()
}

/// 31 by 23 signed big-endian samples of 12 bits, coded by HTJ2K with
/// quantisation, in a JPH file. The second component has half the samples and
/// a way of its own.
fn encode_ht() -> Vec<u8> {
    use emuella_j2k as j2k;
    let plane = |c: u32, width: u32, height: u32| -> Vec<u8> {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| encode_sample(c, x, y)))
            .flat_map(|value| (value as i16 - 300).to_be_bytes())
            .collect()
    };
    let samples = [plane(0, 31, 23), plane(1, 16, 23)];
    let refinement =
        j2k::GeneralEncodeBlockCoder::HighThroughput(j2k::GeneralEncodeHtPasses::Refinement);
    let mut precincts = [(15, 15); 33];
    precincts[0] = (4, 4);
    precincts[1] = (5, 6);
    let own = j2k::GeneralEncodeOptions::default()
        .with_decomposition_levels(1)
        .with_block_coder(refinement)
        .with_precinct_exponents(precincts)
        .coding();
    let step = |exponent, mantissa| j2k::GeneralEncodeStep::new(exponent, mantissa).unwrap();
    let steps = [step(13, 0), step(13, 40), step(13, 80), step(12, 2047)];
    let components = [
        j2k::GeneralEncodeComponent::new(12, true, &samples[0], 62)
            .with_big_endian(true)
            .with_quantization(j2k::GeneralEncodeQuantization::ScalarDerived(step(14, 100)))
            .with_guard_bits(3),
        j2k::GeneralEncodeComponent::new(12, true, &samples[1], 32)
            .with_big_endian(true)
            .with_separation(2, 1)
            .with_quantization(j2k::GeneralEncodeQuantization::ScalarExpounded(&steps))
            .with_coding(&own),
    ];
    j2k::encode_general_file(
        &j2k::GeneralEncodeImage::new(31, 23, &components),
        &j2k::GeneralEncodeOptions::default()
            .with_decomposition_levels(3)
            .with_block_coder(refinement),
        &j2k::GeneralEncodeMarkers::default(),
        &j2k::GeneralEncodeControl::default(),
        &j2k::FileWriteOptions::new(j2k::FileFormat::Jph, j2k::FileColor::Unspecified),
    )
    .unwrap()
}

/// 8 by 8 indices of 2 bits into a palette of three columns, in a JP2 file.
fn encode_palette() -> Vec<u8> {
    use emuella_j2k as j2k;
    let samples: Vec<u8> = (0..8)
        .flat_map(|y| (0..8).map(move |x| encode_sample(0, x, y) as u8 & 3))
        .collect();
    let components = [j2k::GeneralEncodeComponent::new(2, false, &samples, 8)];
    let columns = [j2k::SampleFormat::U8; 3];
    let values = [0, 1, 2, 60, 70, 80, 120, 130, 140, 255, 254, 253];
    let mapping = [0, 1, 2].map(|column| j2k::FileChannelSource::Palette {
        component: 0,
        column,
    });
    j2k::encode_general_file(
        &j2k::GeneralEncodeImage::new(8, 8, &components),
        &j2k::GeneralEncodeOptions::default(),
        &j2k::GeneralEncodeMarkers::default(),
        &j2k::GeneralEncodeControl::default(),
        &j2k::FileWriteOptions::new(j2k::FileFormat::Jp2, j2k::FileColor::Srgb)
            .with_palette(j2k::FilePalette::new(&columns, &values, &mapping)),
    )
    .unwrap()
}

/// 37 by 29 samples of two components, one with a rectangle and one with a mask
/// as its region of interest.
fn encode_regions() -> Vec<u8> {
    use emuella_j2k as j2k;
    let samples = [0, 1].map(|c| -> Vec<u8> {
        (0..29)
            .flat_map(|y| (0..37).map(move |x| encode_sample(c, x, y) as u8))
            .collect()
    });
    let mask: Vec<u8> = (0..29)
        .flat_map(|y| (0..40).map(move |x| u8::from(x > y)))
        .collect();
    let regions = [
        j2k::GeneralEncodeRegion::Rectangle {
            x: 5,
            y: 6,
            width: 12,
            height: 7,
        },
        j2k::GeneralEncodeRegion::Mask {
            samples: &mask,
            stride_bytes: 40,
        },
    ];
    let components = [0, 1].map(|c| {
        j2k::GeneralEncodeComponent::new(8, false, &samples[c], 37).with_region(regions[c])
    });
    j2k::encode_general(
        &j2k::GeneralEncodeImage::new(37, 29, &components),
        &j2k::GeneralEncodeOptions::default(),
    )
    .unwrap()
}

/// 80 by 50 samples of 12 bits under the 2K digital cinema profile.
fn encode_cinema() -> Vec<u8> {
    use emuella_j2k as j2k;
    let samples = [0, 1, 2].map(|c| -> Vec<u8> {
        (0..50)
            .flat_map(|y| (0..80).map(move |x| encode_sample(c, x, y) as u16))
            .flat_map(u16::to_le_bytes)
            .collect()
    });
    let components = samples
        .each_ref()
        .map(|plane| j2k::GeneralEncodeComponent::new(12, false, plane, 160));
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    j2k::encode_general_with(
        &j2k::GeneralEncodeImage::new(80, 50, &components),
        &j2k::GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(5, 5)
            .with_precinct_exponents(precincts)
            .with_progression(j2k::ProgressionOrder::Cprl)
            .with_tile_parts(j2k::GeneralEncodeTileParts::ByComponent)
            .with_profile(j2k::GeneralEncodeProfile::Cinema2k(
                j2k::GeneralEncodeFrameRate::new(24, 1),
            )),
        &j2k::GeneralEncodeMarkers::default().with_tile_part_lengths(true),
        &j2k::GeneralEncodeControl::default(),
    )
    .unwrap()
}

/// Every image that `encode.h` describes, and the first of them in a file.
pub fn encode_fixtures() -> Vec<EncodeFixture> {
    let gray = encode_gray();
    let wrapped = emuella_j2k::wrap_codestream(
        &gray,
        &emuella_j2k::FileWriteOptions::new(
            emuella_j2k::FileFormat::Jp2,
            emuella_j2k::FileColor::Grayscale,
        ),
    )
    .unwrap();
    [
        ("encode-gray", gray),
        ("encode-rgba", encode_rgba()),
        ("encode-ht", encode_ht()),
        ("encode-palette", encode_palette()),
        ("encode-wrapped", wrapped),
        ("encode-regions", encode_regions()),
        ("encode-cinema", encode_cinema()),
    ]
    .map(|(name, bytes)| EncodeFixture { name, bytes })
    .into()
}
