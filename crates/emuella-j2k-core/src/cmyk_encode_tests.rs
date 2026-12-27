//! Images that are labelled as CMYK, at each entry point that encodes an
//! [`ImageView`]. Those that write or imply a colour refuse the label. The
//! general encoder writes none, and takes its samples as they are.

use super::*;
#[cfg(feature = "std")]
use alloc::vec;

fn labelled(components: u16) -> (ImageInfo, Vec<u8>) {
    let layout = ComponentLayout::Interleaved;
    let info =
        ImageInfo::new(5, 4, components, SampleFormat::U8, ColorModel::Cmyk, layout).unwrap();
    let samples = (0..20 * u32::from(components)).map(|at| (at * 37) as u8);
    (info, samples.collect())
}

#[cfg(feature = "std")]
#[test]
fn an_encoder_of_grey_and_rgb_refuses_an_image_in_cmyk() {
    type Encoder = fn(ImageView<'_>) -> Result<Vec<u8>>;
    let encoders: [(&str, Encoder); 9] = [
        ("jp2", |image| encode(image, &EncodeOptions::default())),
        ("raw", |image| {
            let options = EncodeOptions::default().with_format(OutputFormat::J2kCodestream);
            encode(image, &options)
        }),
        ("rate", |image| {
            let options = EncodeOptions::default()
                .with_format(OutputFormat::J2kCodestream)
                .with_decomposition_levels(2)
                .with_transform(WaveletTransform::Irreversible97)
                .with_quality(EncodeQuality::TargetRate {
                    bits_per_pixel: 4.0,
                });
            encode(image, &options)
        }),
        ("limits", |image| {
            let options = EncodeOptions::default()
                .with_format(OutputFormat::J2kCodestream)
                .with_decomposition_levels(2);
            encode_with_limits(image, &options, &LosslessEncodeLimits::default())
        }),
        ("bypass", |image| {
            let options = EncodeOptions::default()
                .with_format(OutputFormat::J2kCodestream)
                .with_decomposition_levels(2);
            let limits = LosslessEncodeLimits::default();
            encode_lossless_bypass_with_limits(image, &options, &limits)
        }),
        ("ht", |image| {
            encode_htj2k(image, &Htj2kEncodeOptions::default())
        }),
        ("jph", |image| {
            encode_htj2k_jph(image, &Htj2kEncodeOptions::default())
        }),
        ("lossy ht", |image| {
            encode_htj2k_lossy(image, &Htj2kLossyEncodeOptions::new(4.0))
        }),
        ("lossy jph", |image| {
            encode_htj2k_lossy_jph(image, &Htj2kLossyEncodeOptions::new(4.0))
        }),
    ];
    for (name, encode) in encoders {
        // The four that it has, and as many as an encoder takes.
        for components in [4, 1, 3] {
            let (mut info, samples) = labelled(components);
            let encoded = |info: &ImageInfo| {
                encode(ImageView::Interleaved {
                    info,
                    samples: &samples,
                    stride_bytes: 5 * usize::from(components),
                })
            };
            let refused = encoded(&info);
            assert!(
                matches!(refused, Err(J2kError::Unsupported { .. })),
                "{name}, {components}: {refused:?}"
            );
            // The label is the reason where the number of components is not.
            info.color_model = match components {
                1 => ColorModel::Grayscale,
                3 => ColorModel::Rgb,
                _ => continue,
            };
            assert_ne!(encoded(&info), refused, "{name}, {components}");
        }
    }
    // `encode_into` refuses it as `encode` does, and leaves its output alone.
    let (info, samples) = labelled(4);
    let image = ImageView::Interleaved {
        info: &info,
        samples: &samples,
        stride_bytes: 20,
    };
    let mut output = vec![7];
    let refused = encode_into(image, &mut output, &EncodeOptions::default());
    assert!(matches!(refused, Err(J2kError::Unsupported { .. })));
    assert_eq!(output, [7]);
}

#[test]
fn the_general_encoder_takes_the_inks_as_components() {
    let (info, samples) = labelled(4);
    let components = general_encode_components(ImageView::Interleaved {
        info: &info,
        samples: &samples,
        stride_bytes: 20,
    })
    .unwrap();
    let image = GeneralEncodeImage::new(5, 4, &components);
    let codestream = encode_general(&image, &GeneralEncodeOptions::default()).unwrap();
    let options = DecodeOptions {
        mode: DecodeMode::Components,
        ..DecodeOptions::default()
    };
    let decoded = decode(&codestream, &options).unwrap();
    // A codestream does not say what its components are.
    assert_eq!(decoded.info.color_model, ColorModel::Unknown);
    let inks = (0..4).map(|ink| samples.iter().skip(ink).step_by(4).copied().collect());
    assert_eq!(decoded.data, ImageData::Planes(inks.collect()));
}
