//! One-level reversible HT with the same planes, transform and cleanup
//! passes on both public encoding routes.

use super::*;
use emuella_j2k::{
    ComponentLayout, Htj2kEncodeOptions, ImageInfo, ImageView, Plane, encode_htj2k,
    encode_htj2k_jph,
};
use emuella_j2k_codestream::{Marker, WaveletTransform, parse};
use sha2::{Digest, Sha256};

#[track_caller]
fn check(
    picture: &Picture,
    raw: &[u8],
    jph: &[u8],
    guards: u8,
    exponents: [u8; 4],
    bound: u8,
    digest: &str,
) {
    let stream = parse(raw).unwrap();
    assert_eq!(stream.siz.capabilities, 0x4000);
    let coding = stream.coding_style.unwrap();
    assert_eq!(coding.decomposition_levels, 1);
    assert_eq!(coding.transform, WaveletTransform::Reversible53);
    assert!(!coding.multiple_component_transform);
    assert_eq!(coding.code_block_style, 0x40);

    let cap = stream.capability.unwrap();
    assert_eq!(cap.pcap, 0x0002_0000);
    let ht = cap.part15.unwrap();
    // In this range of Table 4 the low bits of Ccap15 count from eight.
    assert_eq!(ht.raw, u16::from(bound - 8));
    assert_eq!(ht.cleanup_magnitude_bound, bound);

    let qcd = stream
        .markers
        .iter()
        .find(|m| m.marker == Marker::Qcd)
        .unwrap();
    let payload = &raw[qcd.data_offset..qcd.data_offset + qcd.data_len];
    assert_eq!(payload[0], guards << 5);
    assert_eq!(payload[1..], exponents.map(|e| e << 3));

    assert!(jph.starts_with(JPH_START));
    assert!(jph.ends_with(&boxed(b"jp2c", raw)));
    for encoded in [raw, jph] {
        let image = decode(
            encoded,
            &DecodeOptions::default().with_mode(DecodeMode::Components),
        )
        .unwrap();
        assert_eq!(planes(image.data), picture.samples());
    }
    // The complete JPH pins the raw bytes too. These identities are from
    // Emuella at 610e26c, independently of the calculations above.
    let actual: String = Sha256::digest(jph)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(actual, digest);
}

fn compare(picture: &Picture, fitted: [u8; 4], bound: u8, digests: [&str; 2]) {
    let format = match picture.channels[0].bits {
        8 => SampleFormat::U8,
        16 => SampleFormat::U16_LE,
        _ => unreachable!(),
    };
    let (colour, file_colour) = match picture.channels.len() {
        1 => (ColorModel::Grayscale, FileColor::Grayscale),
        3 => (ColorModel::Rgb, FileColor::Srgb),
        _ => unreachable!(),
    };
    let info = ImageInfo::new(
        picture.width,
        picture.height,
        picture.channels.len() as u16,
        format,
        colour,
        ComponentLayout::Planar,
    )
    .unwrap();
    let stride = picture.width as usize * format.bytes_per_sample();
    let views = picture
        .channels
        .iter()
        .map(|c| Plane::new(&c.samples, picture.width, picture.height, stride, format).unwrap())
        .collect::<Vec<_>>();
    let view = ImageView::Planar {
        info: &info,
        planes: &views,
    };
    let bounded = Htj2kEncodeOptions::default().with_decomposition_levels(1);
    check(
        picture,
        &encode_htj2k(view, &bounded).unwrap(),
        &encode_htj2k_jph(view, &bounded).unwrap(),
        1,
        fitted,
        bound,
        digests[0],
    );

    // E-10 gives two extra bits to HH. Three guard bits then leave
    // two further magnitude planes, also covered by CAP.
    let general = high_throughput().with_decomposition_levels(1);
    let file = FileWriteOptions::new(FileFormat::Jph, file_colour);
    let b = format.bits_per_sample;
    check(
        picture,
        &picture.codestream(&general),
        &picture.file(&general, &file).unwrap(),
        3,
        [b, b + 1, b + 1, b + 2],
        b + 4,
        digests[1],
    );
}

#[test]
fn one_plane_in_ll_uses_the_minimum_cap_bound() {
    // Mid-grey plus one leaves just +1 in LL. Each empty or zero band
    // still gets a plane. The smallest CAP bound is eight.
    let mut grey = Picture::new(2, 2, &[8]);
    grey.channels[0].samples.fill(129);
    compare(
        &grey,
        [1; 4],
        8,
        [
            "8c4a756c97211f4dc3ce4c00efd73c5c9801224344e11ae22abed7ba4c19588b",
            "31ad38f4a86deff479e3c17bdcf10a302d3ac49f52324caaa88b0f2bdc10db85",
        ],
    );
}

#[test]
fn rgb_shares_one_exponent_per_band_across_components() {
    // Each high-pass band reaches its maximum in a different component.
    // For these pairs the 5/3 high pass is a difference. The red columns
    // and green rows give +65535 in HL and LH. The blue checkerboard gives
    // -131070 in HH. All three low-pass results in LL are zero.
    let mut rgb = Picture::new(2, 2, &[16; 3]);
    let max = u16::MAX;
    for (channel, values) in
        rgb.channels
            .iter_mut()
            .zip([[0, max, 0, max], [0, 0, max, max], [0, max, max, 0]])
    {
        channel.samples = values.into_iter().flat_map(u16::to_le_bytes).collect();
    }
    compare(
        &rgb,
        [1, 16, 16, 17],
        17,
        [
            "2fcca197a88bf4f0bf488ac05745db6b766d16c4fc0fc06befca39ac1faefcf4",
            "33ff3504059be8afe43a6be6dd9a9e3cbce5df275972e15d9c2aedc49ea95a35",
        ],
    );
}

#[test]
fn a_single_guard_bit_holds_a_full_ll_band_with_nominal_exponents() {
    // Constant black leaves -128 in LL. Even with E-10's exponent of 8,
    // no guard bits would leave room only for magnitudes through 127.
    let options = high_throughput().with_decomposition_levels(1);
    let black = [0; 4];
    let component = GeneralEncodeComponent::new(8, false, &black, 2);
    let attempt = |guards| {
        let channels = [component.with_guard_bits(guards)];
        encode_general(&GeneralEncodeImage::new(2, 2, &channels), &options)
    };
    assert!(matches!(
        attempt(0),
        Err(J2kError::InvalidParameter {
            parameter: "guard_bits",
            ..
        })
    ));
    let raw = attempt(1).unwrap();
    let mut grey = Picture::new(2, 2, &[8]);
    grey.channels[0].samples.fill(0);
    let file = FileWriteOptions::new(FileFormat::Jph, FileColor::Grayscale);
    let jph = wrap_codestream(&raw, &file).unwrap();
    check(
        &grey,
        &raw,
        &jph,
        1,
        [8, 9, 9, 10],
        10,
        "658389e268c34d59969fd2ce1321a708cce01c5fe090f73e52049fa759a8d5d5",
    );
}
