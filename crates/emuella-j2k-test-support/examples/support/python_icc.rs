//! A file with an ICC profile that only the facade's options render, and the
//! facade's answers to each of those options.

use std::path::Path;

use emuella_j2k::{
    DecodeMode, DecodeOptions, FileColor, FileFormat, FileWriteOptions, GeneralEncodeComponent,
    GeneralEncodeImage, GeneralEncodeOptions, IccRenderingIntent, PartialDecodeOptions, Region,
    ResolutionLevel, encode_general, wrap_codestream,
};
use serde_json::{Value, json};

const SIDE: usize = 16;

fn s15_fixed16(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

/// The element of a tag (ICC.1:2010 7.3).
pub fn element(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&kind[..], &[0; 4], body].concat()
}

/// The PCS illuminant, D50, as an XYZNumber.
pub fn illuminant() -> Vec<u8> {
    [0.9642, 1.0, 0.8249]
        .into_iter()
        .flat_map(s15_fixed16)
        .collect()
}

/// A synthetic version 4.3 profile with a connection space of XYZ (ICC.1:2010
/// 7.1 to 7.3): a description, a copyright and `tags`.
pub fn profile(class: &[u8; 4], space: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let common = [
        (b"desc", element(b"desc", &[0; 8])),
        (b"cprt", element(b"text", b"none")),
    ];
    let tags = common
        .iter()
        .map(|(signature, element)| (*signature, element))
        .chain(
            tags.iter()
                .map(|(signature, element)| (*signature, element)),
        )
        .collect::<Vec<_>>();
    let start = 132 + 12 * tags.len();
    let (mut table, mut elements) = (Vec::new(), Vec::new());
    for (signature, element) in &tags {
        table.extend(*signature);
        table.extend(((start + elements.len()) as u32).to_be_bytes());
        table.extend((element.len() as u32).to_be_bytes());
        elements.extend(*element);
        elements.resize(elements.len().next_multiple_of(4), 0);
    }
    let mut header = vec![0; 128];
    header[..4].copy_from_slice(&((start + elements.len()) as u32).to_be_bytes());
    header[8..10].copy_from_slice(&[4, 0x30]);
    header[12..16].copy_from_slice(class);
    header[16..20].copy_from_slice(space);
    header[20..24].copy_from_slice(b"XYZ ");
    header[36..40].copy_from_slice(b"acsp");
    header[68..80].copy_from_slice(&illuminant());
    let count = (tags.len() as u32).to_be_bytes().to_vec();
    [header, count, table, elements].concat()
}

/// The device to PCS table of four inks (ICC.1:2010 10.8): two grid points in
/// each dimension and straight curves. Each ink lets through a share of the
/// paper's light, so black is not the PCS black and the table's intents and
/// compensation differ.
fn table(paper: f64) -> Vec<u8> {
    let mut body = vec![4, 3, 2, 0];
    for index in 0..9 {
        body.extend(s15_fixed16(if index % 4 == 0 { 1.0 } else { 0.0 }));
    }
    let mut codes = vec![2_u16, 2];
    codes.extend([0, 65535].repeat(4));
    for point in 0..16_u32 {
        for channel in 0..3 {
            let light = (0..4).fold(paper, |light, ink| match point >> (3 - ink) & 1 {
                1 if ink == channel || ink == 3 => light * 0.25,
                1 => light * 0.75,
                _ => light,
            });
            codes.push((light * 32768.0) as u16);
        }
    }
    codes.extend([0, 65535].repeat(3));
    body.extend(codes.iter().flat_map(|code| code.to_be_bytes()));
    element(b"mft2", &body)
}

/// A CMYK output profile with a table for each of the first three intents.
fn cmyk_profile() -> Vec<u8> {
    let white = [0.75; 3]
        .into_iter()
        .flat_map(s15_fixed16)
        .collect::<Vec<_>>();
    profile(
        b"prtr",
        b"CMYK",
        &[
            (b"A2B0", table(0.75)),
            (b"A2B1", table(0.625)),
            (b"A2B2", table(0.5)),
            (b"wtpt", element(b"XYZ ", &white)),
        ],
    )
}

/// A JPH file of four inks.
fn file() -> Vec<u8> {
    let inks: [Vec<u8>; 4] = std::array::from_fn(|ink| {
        (0..SIDE * SIDE)
            .map(|index| ((index % SIDE * (ink + 9) + index / SIDE * (17 - 3 * ink)) % 256) as u8)
            .collect()
    });
    let components = inks
        .iter()
        .map(|ink| GeneralEncodeComponent::new(8, false, ink, SIDE))
        .collect::<Vec<_>>();
    let codestream = encode_general(
        &GeneralEncodeImage::new(SIDE as u32, SIDE as u32, &components),
        &GeneralEncodeOptions::default().with_block_coder(
            emuella_j2k::GeneralEncodeBlockCoder::HighThroughput(
                emuella_j2k::GeneralEncodeHtPasses::Cleanup,
            ),
        ),
    )
    .unwrap();
    wrap_codestream(
        &codestream,
        &FileWriteOptions::new(FileFormat::Jph, FileColor::AnyIccProfile(&cmyk_profile())),
    )
    .unwrap()
}

pub fn fixture(destination: &Path) -> Value {
    let bytes = file();
    std::fs::write(destination.join("any-icc.jph"), &bytes).unwrap();
    let intents = [
        None,
        Some(("perceptual", IccRenderingIntent::Perceptual)),
        Some((
            "media_relative_colorimetric",
            IccRenderingIntent::MediaRelativeColorimetric,
        )),
        Some(("saturation", IccRenderingIntent::Saturation)),
        Some((
            "icc_absolute_colorimetric",
            IccRenderingIntent::IccAbsoluteColorimetric,
        )),
    ];
    let mut source = super::FileSource::new("any-icc", &bytes);
    let mut cases = Vec::new();
    for mode in [DecodeMode::Rendered, DecodeMode::Components] {
        for (intent, compensated) in intents
            .into_iter()
            .flat_map(|intent| [(intent, false), (intent, true)])
        {
            let options = DecodeOptions::default()
                .with_any_icc_profile(intent.map(|(_, intent)| intent))
                .with_icc_black_point_compensation(compensated);
            let rendered = mode == DecodeMode::Rendered;
            let mut request = super::request(rendered, None, None, 0, &[], 0, false, 0);
            request["any_icc_profile"] = json!(intent.map(|(name, _)| name));
            request["icc_black_point_compensation"] = json!(compensated);
            let asked = match mode {
                DecodeMode::Rendered => super::FileRequest::Rendered(options.clone()),
                _ => super::FileRequest::Components(Default::default()),
            };
            let name = format!("any-icc-{}.planes", cases.len());
            cases.push(json!({
                "request": request,
                "rendered_shape": super::rendered_shape(emuella_j2k::decode_shape(&bytes, &options)),
                "describe": super::describe(
                    &bytes,
                    rendered.then(|| {
                        emuella_j2k::decode_component_info(&bytes, &options).map(|_| ())
                    }),
                    &Default::default(),
                ),
                "decode": super::decoded(
                    emuella_j2k::decode(&bytes, &options.with_mode(mode)),
                    destination,
                    &name,
                ),
                "source": source.answer(&asked, destination),
            }));
        }
    }
    // A region at full resolution and one at half of it.
    let region = Region {
        x: 3,
        y: 5,
        width: 9,
        height: 6,
    };
    for discard_levels in [0, 1] {
        let options = PartialDecodeOptions::default()
            .with_region(Some(region))
            .with_resolution(match discard_levels {
                0 => ResolutionLevel::Full,
                discard_levels => ResolutionLevel::Reduced { discard_levels },
            })
            .with_any_icc_profile(Some(IccRenderingIntent::MediaRelativeColorimetric))
            .with_icc_black_point_compensation(true);
        let window = Some((region.x, region.y, region.width, region.height));
        let mut request = super::request(true, window, None, discard_levels, &[], 0, false, 0);
        request["any_icc_profile"] = json!("media_relative_colorimetric");
        request["icc_black_point_compensation"] = json!(true);
        let name = format!("any-icc-{}.planes", cases.len());
        let whole = DecodeOptions::default()
            .with_any_icc_profile(options.any_icc_profile)
            .with_icc_black_point_compensation(true);
        cases.push(json!({
            "request": request,
            "rendered_shape": super::rendered_shape(emuella_j2k::decode_shape(&bytes, &whole)),
            "describe": super::describe(
                &bytes,
                Some(emuella_j2k::decode_rendered_partial_info(&bytes, &options).map(|_| ())),
                &Default::default(),
            ),
            "decode": super::decoded(
                emuella_j2k::decode_rendered_partial(&bytes, &options),
                destination,
                &name,
            ),
            "source": source.answer(&super::FileRequest::RenderedPartial(options), destination),
        }));
    }
    json!({
        "source": source.opened(),
        "name": "any-icc",
        "file": "any-icc.jph",
        "info": super::info(&emuella_j2k::inspect(&bytes, &Default::default()).unwrap()),
        "rendered_shape": super::rendered_shape(emuella_j2k::decode_shape(&bytes, &Default::default())),
        "cases": cases,
    })
}
