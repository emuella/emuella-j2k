//! One-thread control digests from the uninstrumented encoder at
//! 6f90a8c424d08e22bb90068aa34635cfbfd720e2.
//! Keep these fixed across the native architecture jobs.

use emuella_j2k::{
    ComponentLayout, DecodeLimits, DecodeMode, DecodeOptions, GeneralEncodeBlockCoder,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeHtPasses, GeneralEncodeImage,
    GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeQuantization,
    GeneralEncodeStep, ImageData, J2kError, decode, encode_general_into, encode_general_with,
    general_encode_requirements,
};
use emuella_j2k_ht::audit_ht_cleanup;
use sha2::{Digest, Sha256};

const WIDTH: usize = 521;
const HEIGHT: usize = 277;

fn samples(channel: usize) -> Vec<u8> {
    let mut state = 71 + channel as u32;
    (0..WIDTH * HEIGHT)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let (x, y) = (i % WIDTH, i / WIDTH);
            ((x * (channel + 1) + y * 3) / 7 + state as usize % 21 + 23 * channel) as u8
        })
        .collect()
}

#[test]
#[ignore = "optimised native qualification via scripts/check-platform.py"]
fn platform_streams() {
    for (name, channels, ht, exponent, layers, expected_working, digest) in [
        (
            "rgb53",
            3,
            false,
            None,
            GeneralEncodeLayers::One,
            1_869_128,
            "d3d675d03e36d225955ba3b7e44c2ffafb37cb52f70621c6598cba7710a91b12",
        ),
        (
            "ht53",
            1,
            true,
            None,
            GeneralEncodeLayers::Bytes(&[40_000, u64::MAX]),
            715_327,
            "2efe53d5724a9afda6c20cba3a41951db19155cab9bdf8344494ff134923ee42",
        ),
        (
            "grey97",
            1,
            false,
            Some(12),
            GeneralEncodeLayers::One,
            1_871_212,
            "03f7e421aa63a6e17ec343ed5761c39ed903e2add73b96513ace493c2c39a767",
        ),
        (
            "rate97",
            1,
            false,
            Some(10),
            GeneralEncodeLayers::PsnrMillidecibels(&[35_000, 45_000]),
            1_871_636,
            "8ade424dbfc5a995dce25719b9ff5dc5448d740f337567fdf46304c3732de9a4",
        ),
    ] {
        let planes = (0..channels).map(samples).collect::<Vec<_>>();
        let components = planes
            .iter()
            .map(|plane| {
                let component = GeneralEncodeComponent::new(8, false, plane, WIDTH);
                if let Some(exponent) = exponent {
                    component.with_quantization(GeneralEncodeQuantization::ScalarDerived(
                        GeneralEncodeStep::new(exponent, 0).unwrap(),
                    ))
                } else {
                    component
                }
            })
            .collect::<Vec<_>>();
        let image =
            GeneralEncodeImage::new(WIDTH as u32, HEIGHT as u32, &components).with_origin(3, 5);
        let options = GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_component_transform(channels == 3)
            .with_block_coder(if ht {
                GeneralEncodeBlockCoder::HighThroughput(GeneralEncodeHtPasses::Cleanup)
            } else {
                GeneralEncodeBlockCoder::Classic
            });
        let markers = GeneralEncodeMarkers::default().with_quality_layers(layers);
        let control = GeneralEncodeControl::default().with_max_threads(1);
        eprintln!("serial {name}");
        let serial = encode_general_with(&image, &options, &markers, &control).unwrap();
        let hash = Sha256::digest(&serial)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(hash, digest, "{name}");
        let working = general_encode_requirements(&image, &options, &markers)
            .unwrap()
            .working_bytes;
        assert_eq!(working, expected_working, "{name}");
        let control = control.with_max_threads(2);
        let mut output = b"kept".to_vec();
        let length = serial.len() as u64;
        let mut append = |limits| {
            let result = encode_general_into(&image, &mut output, &options, &markers, &limits);
            if result.is_err() {
                assert_eq!(output, b"kept");
            }
            result
        };
        eprintln!("limits {name}");
        for (limit, refused) in [
            ("max_working_bytes", control.with_max_working_bytes(working)),
            (
                "max_output_bytes",
                control.with_max_output_bytes(length - 1),
            ),
        ] {
            assert!(
                matches!(append(refused),
                Err(J2kError::LimitExceeded { limit: found, requested, maximum })
                if limit == found && requested > maximum),
                "{name} {limit}"
            );
        }
        // At this size only the first level has two production grains.
        // Require actual worker joins on both axes for every component.
        eprintln!("parallel {name}");
        append(
            control
                .with_max_output_bytes(length)
                .with_max_working_bytes(4 * working),
        )
        .unwrap();
        eprintln!("decode {name}");
        assert_eq!(&output[..4], b"kept");
        assert!(output[4..] == serial, "{name} codestream differs");

        let options = DecodeOptions::default()
            .with_limits(DecodeLimits::default().with_max_threads(1))
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Planar);
        let (decoded, audit) = audit_ht_cleanup(|| decode(&serial, &options));
        let ImageData::Planes(actual) = decoded.unwrap().data else {
            panic!()
        };
        assert_eq!(actual.len(), planes.len());
        assert!(actual.iter().all(|plane| plane.len() == WIDTH * HEIGHT));
        if ht {
            assert_eq!(audit.sets, 69);
            assert_eq!(audit.native, audit.sets);
            assert_eq!(audit.mismatches, 0);
        }
        let mut peak = 0;
        let mut squares = 0_u64;
        for (&x, &y) in actual.iter().flatten().zip(planes.iter().flatten()) {
            let error = x.abs_diff(y);
            peak = peak.max(error);
            squares += u64::from(error).pow(2);
        }
        if name == "rate97" {
            assert_eq!((peak, squares), (7, 296_981));
        } else {
            assert_eq!((peak, squares), (0, 0));
        }
        eprintln!("complete {name}");
        println!(
            "{name} hash={hash} bytes={} working={working} {audit:?} peak={peak}, sse={squares}",
            serial.len()
        );
    }
}
