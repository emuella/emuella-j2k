#![cfg_attr(not(feature = "std"), no_std)]
#![allow(
    clippy::bool_assert_comparison,
    clippy::cloned_ref_to_slice_refs,
    clippy::too_many_arguments
)]
//! Public Rust API for `emuella-j2k`.
//!
//! This crate owns the pre-release, wrapper-ready surface for JPEG 2000 and HTJ2K
//! callers. Entrypoints accept byte slices or caller-owned buffers, route the
//! current profile-scoped Part 1 decode rows, structurally admitted
//! encode-compatible rows, and native encode
//! profiles through repo-owned Rust codec code. Profiles outside the implemented
//! milestone subset return structured `Unsupported` errors. Bounded HTJ2K/JPH
//! and prepared selective Part 1 profiles are algorithmic; narrower compatibility
//! rows remain explicitly profile-scoped or adapters.

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use emuella_j2k_codestream as codestream;
use emuella_j2k_container as container;
mod general_presentation;
#[cfg(feature = "std")]
mod ht_high_component;
#[cfg(feature = "std")]
mod ht_roi;
mod jp2_presentation;
mod native_planes;

#[cfg(test)]
mod htj2k_encode_tests {
    use super::*;

    const WIDTH: u32 = 257;
    const HEIGHT: u32 = 193;
    const JPH_WIDTH: u32 = 53;
    const JPH_HEIGHT: u32 = 47;

    fn sample_planes(
        width: u32,
        height: u32,
        components: u16,
        sample_format: SampleFormat,
    ) -> Vec<Vec<u8>> {
        let bytes_per_sample = usize::from(sample_format.bits_per_sample).div_ceil(8);
        (0..components)
            .map(|component| {
                let mut samples =
                    Vec::with_capacity(usize::try_from(width * height).unwrap() * bytes_per_sample);
                let modulus = 1_u32 << sample_format.bits_per_sample;
                for y in 0..height {
                    for x in 0..width {
                        let mut value = x
                            .wrapping_add(y.wrapping_mul(width))
                            .wrapping_add(u32::from(component).wrapping_mul(0x9e37_79b9));
                        value ^= value << 13;
                        value ^= value >> 17;
                        value ^= value << 5;
                        value %= modulus;
                        if bytes_per_sample == 1 {
                            samples.push(value as u8);
                        } else {
                            samples.extend_from_slice(&(value as u16).to_le_bytes());
                        }
                    }
                }
                samples
            })
            .collect()
    }

    fn padded_planes(
        width: u32,
        height: u32,
        compact: &[Vec<u8>],
        bytes_per_sample: usize,
    ) -> Vec<Vec<u8>> {
        let row_bytes = usize::try_from(width).unwrap() * bytes_per_sample;
        let stride = row_bytes + 5;
        compact
            .iter()
            .map(|plane| {
                let mut padded = vec![0xa5; stride * usize::try_from(height).unwrap()];
                for row in 0..usize::try_from(height).unwrap() {
                    padded[row * stride..row * stride + row_bytes]
                        .copy_from_slice(&plane[row * row_bytes..(row + 1) * row_bytes]);
                }
                padded
            })
            .collect()
    }

    fn interleave(
        width: u32,
        height: u32,
        compact: &[Vec<u8>],
        bytes_per_sample: usize,
    ) -> (Vec<u8>, usize) {
        let pixel_bytes = compact.len() * bytes_per_sample;
        let row_bytes = usize::try_from(width).unwrap() * pixel_bytes;
        let stride = row_bytes + 7;
        let mut interleaved = vec![0x5a; stride * usize::try_from(height).unwrap()];
        for y in 0..usize::try_from(height).unwrap() {
            for x in 0..usize::try_from(width).unwrap() {
                for (component, plane) in compact.iter().enumerate() {
                    let source = (y * usize::try_from(width).unwrap() + x) * bytes_per_sample;
                    let destination = y * stride + x * pixel_bytes + component * bytes_per_sample;
                    interleaved[destination..destination + bytes_per_sample]
                        .copy_from_slice(&plane[source..source + bytes_per_sample]);
                }
            }
        }
        (interleaved, stride)
    }

    fn assert_one_decomp_case(
        components: u16,
        sample_format: SampleFormat,
        layout: ComponentLayout,
    ) {
        let colour = if components == 1 {
            ColorModel::Grayscale
        } else {
            ColorModel::Rgb
        };
        let info =
            ImageInfo::new(WIDTH, HEIGHT, components, sample_format, colour, layout).unwrap();
        let compact = sample_planes(WIDTH, HEIGHT, components, sample_format);
        let bytes_per_sample = usize::from(sample_format.bits_per_sample).div_ceil(8);
        let options = Htj2kEncodeOptions {
            decomposition_levels: 1,
        };

        let (first, second) = match layout {
            ComponentLayout::Planar => {
                let buffers = padded_planes(WIDTH, HEIGHT, &compact, bytes_per_sample);
                let stride = usize::try_from(WIDTH).unwrap() * bytes_per_sample + 5;
                let planes = buffers
                    .iter()
                    .map(|samples| {
                        Plane::new(samples, WIDTH, HEIGHT, stride, sample_format).unwrap()
                    })
                    .collect::<Vec<_>>();
                let image = ImageView::Planar {
                    info: &info,
                    planes: &planes,
                };
                (
                    encode_htj2k(image, &options).unwrap(),
                    encode_htj2k(image, &options).unwrap(),
                )
            }
            ComponentLayout::Interleaved => {
                let (samples, stride_bytes) = interleave(WIDTH, HEIGHT, &compact, bytes_per_sample);
                let image = ImageView::Interleaved {
                    info: &info,
                    samples: &samples,
                    stride_bytes,
                };
                (
                    encode_htj2k(image, &options).unwrap(),
                    encode_htj2k(image, &options).unwrap(),
                )
            }
        };
        assert_eq!(first, second);

        let parsed = codestream::parse(&first).unwrap();
        assert_eq!(parsed.kind, codestream::CodestreamKind::Htj2k);
        assert_ne!(parsed.siz.capabilities & 0x4000, 0);
        assert!(parsed.capability.is_some());
        let style = parsed.uniform_effective_coding_style().unwrap();
        assert_eq!(style.entropy_coder, codestream::EntropyCoder::HtBlockCoding);
        assert_eq!(style.decomposition_levels, 1);
        assert_eq!(style.transform, codestream::WaveletTransform::Reversible53);
        assert!(!style.multiple_component_transform);

        let decoded = decode(
            &first,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!("{components}-component {sample_format:?} {layout:?} decode failed: {error:?}")
        });
        let ImageData::Planes(decoded_planes) = decoded.data else {
            panic!("ordinary HTJ2K component decode returned interleaved samples");
        };
        assert_eq!(decoded_planes, compact);
    }

    fn assert_jph_image_case(
        image: ImageView<'_>,
        compact: &[Vec<u8>],
        options: &Htj2kEncodeOptions,
    ) {
        let info = image_info(image);
        let raw = encode_htj2k(image, options).unwrap();
        let first = encode_htj2k_jph(image, options).unwrap();
        let second = encode_htj2k_jph(image, options).unwrap();
        assert_eq!(first, second);

        let decode_options = DecodeOptions {
            mode: DecodeMode::Components,
            ..DecodeOptions::default()
        };
        let raw_decoded = decode(&raw, &decode_options).unwrap_or_else(|error| {
            panic!(
                "raw {}-component {:?} {:?} decomposition {} decode failed: {error:?}",
                info.components, info.sample_format, info.layout, options.decomposition_levels
            )
        });
        assert_eq!(raw_decoded.data, ImageData::Planes(compact.to_vec()));

        let parsed_container = container::parse(&first).unwrap();
        assert_eq!(parsed_container.kind, container::ContainerKind::Jph);
        assert_eq!(parsed_container.codestreams.len(), 1);
        assert_eq!(
            parsed_container.primary_codestream(&first).unwrap(),
            Some(raw.as_slice())
        );
        assert_eq!(
            parsed_container.image_header,
            Some(container::ImageHeaderBox {
                width: info.width,
                height: info.height,
                components: info.components,
                bits_per_component: info.sample_format.bits_per_sample - 1,
                compression_type: 7,
                unknown_color_space: false,
                intellectual_property: false,
            })
        );
        assert_eq!(
            parsed_container.color_specification,
            Some(container::ColorSpecificationBox {
                method: container::ColorSpecificationMethod::Enumerated,
                precedence: 0,
                approximation: 0,
                enumerated_color_space: Some(if info.components == 1 {
                    container::EnumeratedColorSpace::Greyscale
                } else {
                    container::EnumeratedColorSpace::SRgb
                }),
            })
        );

        let parsed_codestream = codestream::parse(&raw).unwrap();
        assert_eq!(parsed_codestream.kind, codestream::CodestreamKind::Htj2k);
        let style = parsed_codestream.uniform_effective_coding_style().unwrap();
        assert_eq!(style.decomposition_levels, options.decomposition_levels);
        assert_eq!(style.entropy_coder, codestream::EntropyCoder::HtBlockCoding);
        assert_eq!(style.transform, codestream::WaveletTransform::Reversible53);
        assert!(!style.multiple_component_transform);

        let metadata = inspect(&first, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jph);
        assert_eq!(metadata.support, SupportStatus::Supported);
        assert_eq!(
            metadata.codestream.as_ref().map(|value| value.kind),
            Some(CodestreamKind::Htj2k)
        );
        assert_eq!(
            metadata.container,
            Some(ContainerInfo {
                brand: Some("jph ".into()),
                compatible_brands: vec!["jph ".into()],
                codestream_count: 1,
            })
        );

        let decoded = decode(&first, &decode_options).unwrap_or_else(|error| {
            panic!(
                "JPH {}-component {:?} {:?} decomposition {} decode failed: {error:?}",
                info.components, info.sample_format, info.layout, options.decomposition_levels
            )
        });
        assert_eq!(decoded.data, ImageData::Planes(compact.to_vec()));
    }

    fn assert_jph_case(
        components: u16,
        sample_format: SampleFormat,
        layout: ComponentLayout,
        decomposition_levels: u8,
    ) {
        let colour = if components == 1 {
            ColorModel::Grayscale
        } else {
            ColorModel::Rgb
        };
        let info = ImageInfo::new(
            JPH_WIDTH,
            JPH_HEIGHT,
            components,
            sample_format,
            colour,
            layout,
        )
        .unwrap();
        let compact = sample_planes(JPH_WIDTH, JPH_HEIGHT, components, sample_format);
        let bytes_per_sample = usize::from(sample_format.bits_per_sample).div_ceil(8);
        let options = Htj2kEncodeOptions {
            decomposition_levels,
        };

        match layout {
            ComponentLayout::Planar => {
                let buffers = padded_planes(JPH_WIDTH, JPH_HEIGHT, &compact, bytes_per_sample);
                let stride = usize::try_from(JPH_WIDTH).unwrap() * bytes_per_sample + 5;
                let planes = buffers
                    .iter()
                    .map(|samples| {
                        Plane::new(samples, JPH_WIDTH, JPH_HEIGHT, stride, sample_format).unwrap()
                    })
                    .collect::<Vec<_>>();
                assert_jph_image_case(
                    ImageView::Planar {
                        info: &info,
                        planes: &planes,
                    },
                    &compact,
                    &options,
                );
            }
            ComponentLayout::Interleaved => {
                let (samples, stride_bytes) =
                    interleave(JPH_WIDTH, JPH_HEIGHT, &compact, bytes_per_sample);
                assert_jph_image_case(
                    ImageView::Interleaved {
                        info: &info,
                        samples: &samples,
                        stride_bytes,
                    },
                    &compact,
                    &options,
                );
            }
        }
    }

    fn assert_grayscale_u16_one_decomp_round_trip(width: u32, height: u32, samples: &[u16]) {
        let native = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U16_LE,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let image = ImageView::Interleaved {
            info: &info,
            samples: &native,
            stride_bytes: usize::try_from(width).unwrap() * 2,
        };
        let options = Htj2kEncodeOptions {
            decomposition_levels: 1,
        };
        let first = encode_htj2k(image, &options).unwrap();
        let second = encode_htj2k(image, &options).unwrap();
        assert_eq!(first, second, "{width}x{height} output is not repeatable");

        let decoded = decode(
            &first,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap_or_else(|error| panic!("{width}x{height} decode failed: {error:?}"));
        assert_eq!(decoded.data, ImageData::Planes(vec![native]));
    }

    #[test]
    fn one_decomp_raw_ht_matrix_is_repeatable_structural_and_lossless() {
        for components in [1, 3] {
            for sample_format in [SampleFormat::U8, SampleFormat::U16_LE] {
                for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
                    assert_one_decomp_case(components, sample_format, layout);
                }
            }
        }
    }

    #[test]
    fn jph_ht_matrix_is_repeatable_structural_payload_identical_and_lossless() {
        for decomposition_levels in [0, 1] {
            for components in [1, 3] {
                for sample_format in [SampleFormat::U8, SampleFormat::U16_LE] {
                    for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
                        assert_jph_case(components, sample_format, layout, decomposition_levels);
                    }
                }
            }
        }
    }

    #[test]
    fn zero_decomp_public_output_still_matches_the_existing_codec_path() {
        let samples = (0..17 * 13)
            .map(|index| ((index * 29 + index / 17 * 7 + 3) & 0xff) as u8)
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            17,
            13,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let image = ImageView::Interleaved {
            info: &info,
            samples: &samples,
            stride_bytes: 17,
        };
        let public = encode_htj2k(image, &Htj2kEncodeOptions::default()).unwrap();
        let existing =
            codestream::encode_htj2k_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
                width: 17,
                height: 13,
                samples: &samples,
                stride_bytes: 17,
            })
            .unwrap();
        assert_eq!(public, existing);
    }

    #[test]
    fn one_decomp_sparse_linear_u8_rows_round_trip() {
        let width = 53_u32;
        let height = 2_u32;
        let samples = (0..width * height)
            .map(|index| (index % width) as u8)
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let encoded = encode_htj2k(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: usize::try_from(width).unwrap(),
            },
            &Htj2kEncodeOptions {
                decomposition_levels: 1,
            },
        )
        .unwrap();
        let decoded = decode(
            &encoded,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(decoded.data, ImageData::Planes(vec![samples]));
    }

    #[test]
    fn one_decomp_nonconstant_single_axis_images_round_trip() {
        let cases = [
            (1_u32, 2_u32, SampleFormat::U8, vec![0, 255]),
            (2, 1, SampleFormat::U8, vec![0, 255]),
            (
                1,
                2,
                SampleFormat::U16_LE,
                [0_u16, u16::MAX]
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ),
            (
                2,
                1,
                SampleFormat::U16_LE,
                [0_u16, u16::MAX]
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ),
        ];

        for (width, height, sample_format, samples) in cases {
            let info = ImageInfo::new(
                width,
                height,
                1,
                sample_format,
                ColorModel::Grayscale,
                ComponentLayout::Interleaved,
            )
            .unwrap();
            let image = ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: usize::try_from(width).unwrap()
                    * usize::from(sample_format.bits_per_sample).div_ceil(8),
            };
            let options = Htj2kEncodeOptions {
                decomposition_levels: 1,
            };
            let first = encode_htj2k(image, &options).unwrap();
            let second = encode_htj2k(image, &options).unwrap();
            assert_eq!(first, second);

            let parsed = codestream::parse(&first).unwrap();
            assert_eq!(parsed.kind, codestream::CodestreamKind::Htj2k);
            let style = parsed.uniform_effective_coding_style().unwrap();
            assert_eq!(style.decomposition_levels, 1);
            assert_eq!(style.transform, codestream::WaveletTransform::Reversible53);
            assert_eq!(style.entropy_coder, codestream::EntropyCoder::HtBlockCoding);

            let decoded = decode(
                &first,
                &DecodeOptions {
                    mode: DecodeMode::Components,
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!(decoded.data, ImageData::Planes(vec![samples]));
        }
    }

    #[test]
    fn one_decomp_full_range_u16_boundary_patterns_round_trip() {
        for (width, height) in [
            (1_u32, 1_u32),
            (2, 2),
            (3, 3),
            (4, 4),
            (23, 23),
            (53, 53),
            (63, 63),
            (64, 64),
            (65, 65),
            (65, 63),
            (63, 65),
            (129, 65),
            (257, 193),
        ] {
            let count = usize::try_from(width * height).unwrap();
            let mut patterns = vec![vec![0_u16; count], vec![u16::MAX; count]];
            patterns.push(
                (0..count)
                    .map(|index| if index % 2 == 0 { 0 } else { u16::MAX })
                    .collect(),
            );
            patterns.push(
                (0..count)
                    .map(|index| {
                        if (index / usize::try_from(width).unwrap()) % 2 == 0 {
                            0
                        } else {
                            u16::MAX
                        }
                    })
                    .collect(),
            );
            patterns.push(
                (0..count)
                    .map(|index| {
                        let x = index % usize::try_from(width).unwrap();
                        let y = index / usize::try_from(width).unwrap();
                        if (x + y) % 2 == 0 { 0 } else { u16::MAX }
                    })
                    .collect(),
            );
            patterns.push(
                (0..count)
                    .map(|index| {
                        let x = index % usize::try_from(width).unwrap();
                        let y = index / usize::try_from(width).unwrap();
                        if (x + y) % 2 == 0 { u16::MAX } else { 0 }
                    })
                    .collect(),
            );
            for position in [0, count / 2, count - 1] {
                let mut single_maximum = vec![0_u16; count];
                single_maximum[position] = u16::MAX;
                patterns.push(single_maximum);

                let mut single_minimum = vec![u16::MAX; count];
                single_minimum[position] = 0;
                patterns.push(single_minimum);
            }

            for samples in patterns {
                assert_grayscale_u16_one_decomp_round_trip(width, height, &samples);
            }
        }
    }

    #[test]
    fn ht_encode_decomposition_and_profile_boundaries_fail_closed() {
        let samples = vec![0_u8; 8 * 8];
        let info = ImageInfo::new(
            8,
            8,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let image = ImageView::Interleaved {
            info: &info,
            samples: &samples,
            stride_bytes: 8,
        };
        for decomposition_levels in [2, u8::MAX] {
            assert!(matches!(
                encode_htj2k(
                    image,
                    &Htj2kEncodeOptions {
                        decomposition_levels,
                    },
                ),
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::WaveletTransform,
                    ..
                })
            ));
            assert!(matches!(
                encode_htj2k_jph(
                    image,
                    &Htj2kEncodeOptions {
                        decomposition_levels,
                    },
                ),
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::WaveletTransform,
                    ..
                })
            ));
        }

        let two_component_info = ImageInfo::new(
            8,
            8,
            2,
            SampleFormat::U8,
            ColorModel::Unknown,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        assert!(matches!(
            encode_htj2k(
                ImageView::Interleaved {
                    info: &two_component_info,
                    samples: &[0_u8; 8 * 8 * 2],
                    stride_bytes: 16,
                },
                &Htj2kEncodeOptions {
                    decomposition_levels: 1,
                },
            ),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));
        assert!(matches!(
            encode_htj2k_jph(
                ImageView::Interleaved {
                    info: &two_component_info,
                    samples: &[0_u8; 8 * 8 * 2],
                    stride_bytes: 16,
                },
                &Htj2kEncodeOptions {
                    decomposition_levels: 1,
                },
            ),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));

        for sample_format in [
            SampleFormat::with_byte_order(16, false, Some(SampleEndian::Big)).unwrap(),
            SampleFormat::with_byte_order(16, true, Some(SampleEndian::Little)).unwrap(),
            SampleFormat::with_byte_order(12, false, Some(SampleEndian::Little)).unwrap(),
        ] {
            let unsupported_info = ImageInfo::new(
                8,
                8,
                1,
                sample_format,
                ColorModel::Grayscale,
                ComponentLayout::Interleaved,
            )
            .unwrap();
            assert!(matches!(
                encode_htj2k(
                    ImageView::Interleaved {
                        info: &unsupported_info,
                        samples: &[0_u8; 8 * 8 * 2],
                        stride_bytes: 16,
                    },
                    &Htj2kEncodeOptions {
                        decomposition_levels: 1,
                    },
                ),
                Err(J2kError::Unsupported { .. })
            ));
        }

        assert!(matches!(
            codestream::encode_htj2k_grayscale_u8_one_decomp(codestream::GrayscaleU8Encode {
                width: u32::MAX,
                height: 2,
                samples: &[],
                stride_bytes: usize::MAX,
            }),
            Err(codestream::CodestreamError::SizeOverflow)
        ));
    }
}

#[cfg(all(test, feature = "std"))]
mod htj2k_codestream_component_zero_tests {
    use super::*;

    fn codestream_component_zero() -> PartialDecodeOptions {
        PartialDecodeOptions::default()
            .with_components(ComponentSelection::Indices(vec![0]))
            .with_target_layout(ComponentLayout::Planar)
            .with_component_domain(ComponentDomain::Codestream)
    }

    /// The codestream-domain partial request for component zero returns what
    /// the full decoder's HTJ2K route returns for an explicit component-zero
    /// selection, with agreeing descriptions and caller-owned output.
    fn assert_served_as_full_component_zero(bytes: &[u8]) -> Vec<bool> {
        assert!(component_domains_differ(bytes, &ComponentSelection::Indices(vec![0])).unwrap());
        let full = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let (expected, route) = decode_with_route(bytes, &full).unwrap();
        assert_eq!(route, DecodeRoute::AlgorithmicHtj2k);
        let options = codestream_component_zero();
        for options in [
            options.clone(),
            options
                .clone()
                .with_resolution(ResolutionLevel::Reduced { discard_levels: 0 }),
        ] {
            let (image, route) = decode_partial_with_route(bytes, &options).unwrap();
            assert_eq!(route, DecodeRoute::ProfileScoped);
            assert_eq!(image, expected);
            assert_eq!(decode_partial_info(bytes, &options).unwrap(), expected.info);
            assert_eq!(
                decode_partial_component_info(bytes, &options).unwrap(),
                expected.component_info
            );
        }
        let component = &expected.component_info[0];
        let bytes_per_sample = usize::from(component.sample_format.bits_per_sample.div_ceil(8));
        let row = component.width as usize * bytes_per_sample;
        let stride = row + 3;
        let mut caller = vec![0x5a; stride * component.height as usize];
        let mut planes = [PlaneMut::new(
            &mut caller,
            component.width,
            component.height,
            stride,
            component.sample_format,
        )
        .unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &expected.info,
            planes: &mut planes,
        };
        decode_partial_into(bytes, &mut target, &options).unwrap();
        let ImageData::Planes(expected_planes) = &expected.data else {
            panic!("planar output");
        };
        for (actual, expected) in caller.chunks(stride).zip(expected_planes[0].chunks(row)) {
            assert_eq!(&actual[..row], expected);
            assert!(actual[row..].iter().all(|byte| *byte == 0x5a));
        }
        // Every other codestream-domain shape stays outside this route. The
        // general Part 1 path may serve it instead; the caller names which.
        [
            options.clone().with_components(ComponentSelection::All),
            options.clone().with_max_quality_layers(Some(1)),
        ]
        .iter()
        .map(|other| {
            general_part1_serves_partial(bytes, other) || {
                assert!(decode_partial(bytes, other).is_err());
                false
            }
        })
        .collect()
    }

    #[test]
    fn native_mct_grid_serves_codestream_component_zero() {
        let bytes = codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3))
            .unwrap();
        assert_eq!(assert_served_as_full_component_zero(&bytes), [false, false]);
        // The image domain keeps its previous answer.
        let image_domain =
            codestream_component_zero().with_component_domain(ComponentDomain::Image);
        assert!(decode_partial(&bytes, &image_domain).is_err());
    }

    #[test]
    fn native_mct_grid_refuses_other_codestream_domain_shapes() {
        // The native MCT grid fixture is HTJ2K with a component transform, so
        // every codestream-domain shape other than component zero at full
        // quality needs a route that stops before the inverse transform. No
        // route offers one: the request, its descriptions and caller-owned
        // output all refuse it with the same typed error.
        let bytes = codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3))
            .unwrap();
        let options = codestream_component_zero();
        fn refused<T>(result: Result<T>) {
            assert!(matches!(
                result,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::PartialDecodeMode,
                    detail,
                }) if detail.contains("before the inverse transform")
            ));
        }
        let (expected, _) = decode_partial_with_route(&bytes, &options).unwrap();
        for other in [
            options.clone().with_components(ComponentSelection::All),
            options.clone().with_max_quality_layers(Some(1)),
        ] {
            refused(decode_partial(&bytes, &other));
            refused(decode_partial_info(&bytes, &other));
            refused(decode_partial_component_info(&bytes, &other));
            let component = &expected.component_info[0];
            let row = component.width as usize
                * usize::from(component.sample_format.bits_per_sample.div_ceil(8));
            let mut caller = vec![0x3c; row * component.height as usize];
            let mut planes = [PlaneMut::new(
                &mut caller,
                component.width,
                component.height,
                row,
                component.sample_format,
            )
            .unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &expected.info,
                planes: &mut planes,
            };
            refused(decode_partial_into(&bytes, &mut target, &other));
            assert!(caller.iter().all(|byte| *byte == 0x3c));
        }
    }

    #[test]
    fn high_component_route_serves_codestream_component_zero() {
        let bytes = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
        assert_eq!(assert_served_as_full_component_zero(&bytes), [false, true]);
        // Components the transformation does not couple coincide in both
        // domains.
        assert!(!component_domains_differ(&bytes, &ComponentSelection::Indices(vec![3])).unwrap());
    }

    #[test]
    fn untransformed_codestreams_have_one_component_domain() {
        let samples = (0..35 * 41)
            .map(|i| ((i * 31 + i / 35 * 13) % 251) as u8)
            .collect::<Vec<_>>();
        let bytes = codestream::encode_htj2k_grayscale_u8_native_component_grid_test_fixture(
            70, 123, 1023, 1534, 1020, 1530, 2, 3, &samples,
        )
        .unwrap();
        assert!(!component_domains_differ(&bytes, &ComponentSelection::All).unwrap());
        assert!(
            prepare_htj2k_codestream_component_zero_target(&bytes, &codestream_component_zero())
                .unwrap()
                .is_none()
        );
        assert!(component_domains_differ(b"not a codestream", &ComponentSelection::All).is_err());
    }
}

#[cfg(test)]
mod htj2k_native_component_grid_tests {
    use super::*;

    #[test]
    fn native_mct_multitile_routes_preserve_component_zero_and_atomicity() {
        let bytes = codestream::encode_htj2k_native_mct_grid_test_fixture((31, 23), (0, 0), (4, 3))
            .unwrap();
        let options = options();
        let expected = (0..35 * 41)
            .map(|i| ((i % 251 + 2 * ((i * 3 + 17) % 251) + (i * 7 + 29) % 251) / 4) as u8)
            .collect::<Vec<_>>();
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let shape = decode_shape(&bytes, &options).unwrap();
        let owned = decode(&bytes, &options).unwrap();
        assert_eq!(shape.image_info().unwrap(), owned.info);
        assert_eq!((shape.width, shape.height), (140, 123));
        assert_eq!(owned.component_info.len(), 1);
        let component = &owned.component_info[0];
        assert_eq!((component.width, component.height), (35, 41));
        assert_eq!((component.x_origin, component.y_origin), (8, 8));
        assert_eq!(
            (
                component.horizontal_separation,
                component.vertical_separation
            ),
            (4, 3)
        );
        assert_eq!(component.source_component, Some(0));
        assert!(matches!(&owned.data, ImageData::Planes(planes) if planes == &[expected.clone()]));
        let mut workspace = Htj2kDecodeWorkspace::new();
        for _ in 0..2 {
            assert_eq!(
                decode_htj2k_with_workspace(&bytes, &options, &mut workspace)
                    .unwrap()
                    .unwrap(),
                owned
            );
        }
        let mut caller = vec![0x93; 42 * 41];
        let mut planes = [PlaneMut::new(&mut caller, 35, 41, 42, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &owned.info,
            planes: &mut planes,
        };
        decode_into(&bytes, &mut target, &options).unwrap();
        for (actual, expected) in caller
            .as_chunks::<42>()
            .0
            .iter()
            .zip(expected.as_chunks::<35>().0.iter())
        {
            assert_eq!(&actual[..35], expected);
            assert!(actual[35..].iter().all(|byte| *byte == 0x93));
        }
        for rejected in [
            DecodeOptions {
                requested_components: ComponentSelection::All,
                ..options.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![1]),
                ..options.clone()
            },
            DecodeOptions {
                mode: DecodeMode::Rendered,
                ..options.clone()
            },
            DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..options.clone()
            },
            DecodeOptions {
                max_quality_layers: Some(1),
                ..options.clone()
            },
        ] {
            assert!(decode_shape(&bytes, &rejected).is_err());
            assert!(decode(&bytes, &rejected).is_err());
        }
        assert!(decode_partial(&bytes, &PartialDecodeOptions::default()).is_err());
        let parsed = codestream::parse(&bytes).unwrap();
        let tile = parsed.tiles.last().unwrap();
        let end = tile.payload_offset.unwrap() + tile.payload_len.unwrap();
        let mut corrupt = bytes.clone();
        // Last tile, first layer, component zero: a late entropy failure must
        // not publish any previously reconstructed tile to caller storage.
        let start = tile.payload_offset.unwrap();
        let contributions = codestream::parse_default_precinct_lrcp_packets(
            &bytes,
            &parsed,
            codestream::TileRect {
                tile_index: 3,
                tile_x: 1,
                tile_y: 1,
                x: 97,
                y: 73,
                width: 43,
                height: 50,
            },
            &bytes[start..end],
        )
        .unwrap();
        let block = contributions
            .iter()
            .rev()
            .find(|block| block.component_index == 0)
            .unwrap();
        let block_end = start + block.payload_offset + block.codeword_len;
        corrupt[block_end - 2..block_end].fill(0);
        assert!(
            codestream::prepare_htj2k_native_component_grid_decode(&corrupt)
                .unwrap()
                .is_some()
        );
        let mut jph = Vec::new();
        write_jph_encode_output(metadata.image.as_ref().unwrap(), &bytes, &mut jph).unwrap();
        assert!(matches!(
            inspect(&jph, &InspectOptions::default()).unwrap().support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::InputFormat,
                ..
            }
        ));
        for rejected_input in [&corrupt[..], &bytes[..end - 1], &jph[..]] {
            let mut caller = vec![0x93; 35 * 41];
            let mut planes = [PlaneMut::new(&mut caller, 35, 41, 35, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &owned.info,
                planes: &mut planes,
            };
            assert!(decode_into(rejected_input, &mut target, &options).is_err());
            assert!(caller.iter().all(|sample| *sample == 0x93));
        }
    }

    fn fixture() -> (Vec<u8>, Vec<u8>) {
        let samples = (0..35 * 41)
            .map(|i| ((i * 31 + i / 35 * 13) % 251) as u8)
            .collect::<Vec<_>>();
        let bytes = codestream::encode_htj2k_grayscale_u8_native_component_grid_test_fixture(
            70, 123, 1023, 1534, 1020, 1530, 2, 3, &samples,
        )
        .unwrap();
        (bytes, samples)
    }

    fn options() -> DecodeOptions {
        DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        }
    }

    #[test]
    fn native_grid_public_routes_preserve_component_shapes_and_padding() {
        let (bytes, samples) = fixture();
        let options = options();
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let owned = decode(&bytes, &options).unwrap();
        let shape = decode_shape(&bytes, &options).unwrap();
        assert_eq!((shape.width, shape.height), (70, 123));
        assert_eq!(shape.image_info().unwrap(), owned.info);
        let component = &owned.component_info[0];
        assert_eq!((component.width, component.height), (35, 41));
        assert_eq!((component.x_origin, component.y_origin), (512, 512));
        assert_eq!(
            (
                component.horizontal_separation,
                component.vertical_separation
            ),
            (2, 3)
        );
        assert_eq!(component.source_component, Some(0));
        assert!(matches!(&owned.data, ImageData::Planes(planes) if planes == &[samples.clone()]));
        let mut workspace = Htj2kDecodeWorkspace::new();
        for selection in [
            ComponentSelection::All,
            ComponentSelection::Indices(vec![0]),
        ] {
            let selected = DecodeOptions {
                requested_components: selection,
                ..options.clone()
            };
            let repeated = decode_htj2k_with_workspace(&bytes, &selected, &mut workspace)
                .unwrap()
                .unwrap();
            assert_eq!(
                repeated.info,
                decode_shape(&bytes, &selected)
                    .unwrap()
                    .image_info()
                    .unwrap()
            );
            assert_eq!(repeated.component_info, owned.component_info);
            assert_eq!(repeated.data, owned.data);
            assert_eq!(repeated, decode(&bytes, &selected).unwrap());
        }
        let stride = 42;
        let mut caller = vec![0xa6; stride * 41];
        let mut planes = [PlaneMut::new(&mut caller, 35, 41, stride, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &owned.info,
            planes: &mut planes,
        };
        decode_into(&bytes, &mut target, &options).unwrap();
        for (row, expected) in samples.as_chunks::<35>().0.iter().enumerate() {
            assert_eq!(&caller[row * stride..row * stride + 35], expected);
            assert!(
                caller[row * stride + 35..(row + 1) * stride]
                    .iter()
                    .all(|b| *b == 0xa6)
            );
        }
    }

    #[test]
    fn native_grid_jph_inspection_and_decode_reject_without_publishing() {
        let (bytes, _) = fixture();
        let options = options();
        let info = inspect(&bytes, &InspectOptions::default())
            .unwrap()
            .image
            .unwrap();
        let mut jph = Vec::new();
        write_jph_encode_output(&info, &bytes, &mut jph).unwrap();
        let metadata = inspect(&jph, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jph);
        assert!(matches!(
            metadata.support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::InputFormat,
                ..
            }
        ));
        assert!(decode_shape(&jph, &options).is_err());
        assert!(decode(&jph, &options).is_err());
        assert!(
            decode_htj2k_with_workspace(&jph, &options, &mut Htj2kDecodeWorkspace::new()).is_err()
        );
        let mut caller = vec![0x93; 35 * 41];
        let mut planes = [PlaneMut::new(&mut caller, 35, 41, 35, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_into(&jph, &mut target, &options).is_err());
        assert!(caller.iter().all(|sample| *sample == 0x93));
    }

    #[test]
    fn native_grid_rejects_excluded_requests_and_late_failure_atomically() {
        let (bytes, _) = fixture();
        let options = options();
        let info = decode_shape(&bytes, &options)
            .unwrap()
            .image_info()
            .unwrap();
        for rejected in [
            DecodeOptions {
                mode: DecodeMode::Rendered,
                ..options.clone()
            },
            DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..options.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![1]),
                ..options.clone()
            },
            DecodeOptions {
                max_quality_layers: Some(1),
                ..options.clone()
            },
        ] {
            assert!(decode_shape(&bytes, &rejected).is_err());
            assert!(decode(&bytes, &rejected).is_err());
        }
        let parsed = codestream::parse(&bytes).unwrap();
        let tile = parsed.tiles[0];
        let end = tile.payload_offset.unwrap() + tile.payload_len.unwrap();
        let mut corrupt = bytes.clone();
        corrupt[end - 2..end].fill(0);
        assert!(
            codestream::prepare_htj2k_native_component_grid_decode(&corrupt)
                .unwrap()
                .is_some()
        );
        for input in [&corrupt, &bytes[..bytes.len() - 3]] {
            let mut caller = vec![0x93; 35 * 41];
            let mut planes = [PlaneMut::new(&mut caller, 35, 41, 35, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_into(input, &mut target, &options).is_err());
            assert!(caller.iter().all(|b| *b == 0x93));
        }
        let mut caller = vec![0x93; 34 * 41];
        let mut planes = [PlaneMut::new(&mut caller, 34, 41, 34, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_into(&bytes, &mut target, &options).is_err());
        assert!(caller.iter().all(|b| *b == 0x93));
        assert!(decode_partial(&bytes, &PartialDecodeOptions::default()).is_err());
    }
}

#[cfg(test)]
mod htj2k_reduced_component_tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let width = 49_u32;
        let height = 49_u32;
        let samples = (0..width * height)
            .flat_map(|index| {
                let x = index % width;
                let y = index / width;
                let value = ((x * 17 + y * 23 + 11) % 251) as u8;
                [value, value, value]
            })
            .collect::<Vec<_>>();
        codestream::encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
            codestream::RgbU8Encode {
                width,
                height,
                samples: &samples,
                stride_bytes: width as usize * 3,
            },
            5,
        )
        .unwrap()
    }

    fn irreversible_fixture() -> Vec<u8> {
        codestream::encode_htj2k_irreversible_reduced_component_test_fixture().unwrap()
    }

    /// A reversible RGB fixture with one decomposition level, which the HT
    /// lossless branch decodes in full.
    fn lossless_fixture() -> Vec<u8> {
        let (width, height) = (49_u32, 49_u32);
        let samples = (0..width * height)
            .flat_map(|index| {
                let value =
                    u8::try_from((index % width * 17 + index / width * 23 + 11) % 251).unwrap();
                [value, value / 2, 255 - value]
            })
            .collect::<Vec<_>>();
        codestream::encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
            codestream::RgbU8Encode {
                width,
                height,
                samples: &samples,
                stride_bytes: width as usize * 3,
            },
            1,
        )
        .unwrap()
    }

    /// A lossy RGB codestream from the project's HT encoder, which the HT
    /// lossy branch decodes in full, and its JPH wrapping.
    fn lossy_fixtures() -> [Vec<u8>; 2] {
        let (width, height) = (64_u32, 48_u32);
        let samples = (0..width * height)
            .flat_map(|index| {
                let value =
                    u8::try_from((index % width * 7 + index / width * 13 + 5) % 251).unwrap();
                [value, value / 3, 255 - value]
            })
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            width,
            height,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let image = ImageView::Interleaved {
            info: &info,
            samples: &samples,
            stride_bytes: width as usize * 3,
        };
        let options = Htj2kLossyEncodeOptions {
            bits_per_pixel: 2.0,
        };
        [
            encode_htj2k_lossy(image, &options).unwrap(),
            encode_htj2k_lossy_jph(image, &options).unwrap(),
        ]
    }

    fn options() -> PartialDecodeOptions {
        PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 2 },
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        }
    }

    #[test]
    fn public_owned_metadata_and_caller_planar_routes_agree() {
        let input = fixture();
        let options = options();
        let info = decode_partial_info(&input, &options).unwrap();
        assert_eq!((info.width, info.height, info.components), (13, 13, 1));
        assert_eq!(info.sample_format, SampleFormat::U8);
        assert_eq!(info.color_model, ColorModel::Unknown);
        let component_info = decode_partial_component_info(&input, &options).unwrap();
        assert_eq!(component_info.len(), 1);
        assert_eq!(component_info[0].source_component, Some(0));
        assert_eq!(
            (component_info[0].width, component_info[0].height),
            (13, 13)
        );

        let owned = decode_partial(&input, &options).unwrap();
        let ImageData::Planes(owned_planes) = &owned.data else {
            panic!("bounded reduced HT output was not planar")
        };
        let mut caller = vec![0x5a_u8; 13 * 13];
        let mut planes = [PlaneMut::new(&mut caller, 13, 13, 13, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_partial_into(&input, &mut target, &options).unwrap();
        assert_eq!(caller, owned_planes[0]);
        assert!(caller.iter().any(|sample| *sample != caller[0]));
    }

    #[test]
    fn public_irreversible_owned_metadata_component_and_caller_routes_agree() {
        let input = irreversible_fixture();
        let options = options();
        let inspected = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(inspected.format, InputFormat::Htj2kCodestream);
        assert_eq!(inspected.image.as_ref().unwrap().components, 1);
        assert_eq!(
            inspected.codestream.as_ref().unwrap().transform,
            Some(WaveletTransform::Irreversible97)
        );
        // The general Part 1 path decodes the whole codestream in component
        // mode, so support classification reports it as supported.
        assert!(matches!(inspected.support, SupportStatus::Supported));
        let info = decode_partial_info(&input, &options).unwrap();
        assert_eq!((info.width, info.height, info.components), (5, 10, 1));
        assert_eq!(info.sample_format, SampleFormat::U8);
        assert_eq!(info.color_model, ColorModel::Unknown);
        let component_info = decode_partial_component_info(&input, &options).unwrap();
        assert_eq!(component_info.len(), 1);
        assert_eq!(component_info[0].source_component, Some(0));
        assert_eq!((component_info[0].width, component_info[0].height), (5, 10));

        let owned = decode_partial(&input, &options).unwrap();
        let ImageData::Planes(owned_planes) = &owned.data else {
            panic!("bounded reduced irreversible HT output was not planar")
        };
        assert_eq!(
            owned_planes[0],
            [
                79, 139, 152, 149, 84, 196, 74, 119, 142, 105, 115, 119, 156, 134, 134, 139, 110,
                168, 150, 53, 141, 143, 120, 113, 129, 230, 96, 92, 186, 111, 123, 100, 107, 148,
                158, 95, 98, 159, 155, 56, 97, 124, 133, 113, 112, 143, 88, 111, 158, 91,
            ]
        );
        let mut caller = vec![0x5a_u8; 5 * 10];
        let mut planes = [PlaneMut::new(&mut caller, 5, 10, 5, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_partial_into(&input, &mut target, &options).unwrap();
        assert_eq!(caller, owned_planes[0]);
    }

    #[test]
    fn heterogeneous_reduced_public_routes_are_atomic() {
        let input =
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap();
        let request = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 5 },
            ..options()
        };
        let info = decode_partial_info(&input, &request).unwrap();
        assert_eq!((info.width, info.height, info.components), (3, 4, 1));
        assert_eq!(
            info.sample_format,
            SampleFormat::with_byte_order(12, true, Some(SampleEndian::Little)).unwrap()
        );
        let owned = decode_partial(&input, &request).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(
            decode_partial_component_info(&input, &request).unwrap(),
            owned.component_info
        );
        let ImageData::Planes(expected) = owned.data else {
            panic!("expected planar output");
        };
        let mut caller = vec![0xa6; 10 * 4];
        {
            let mut planes = [PlaneMut::new(&mut caller, 3, 4, 10, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_partial_into(&input, &mut target, &request).unwrap();
        }
        for (row, expected) in expected[0].as_chunks::<6>().0.iter().enumerate() {
            assert_eq!(&caller[row * 10..row * 10 + 6], expected);
            assert!(
                caller[row * 10 + 6..(row + 1) * 10]
                    .iter()
                    .all(|&value| value == 0xa6)
            );
        }
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        // The general Part 1 path decodes the whole codestream, so support
        // classification reports it as supported, and the general
        // presentation renders it.
        assert!(matches!(metadata.support, SupportStatus::Supported));
        assert_general_presentation_renders(&input);
        let parsed = codestream::parse(&input).unwrap();
        let offset = |kind| {
            parsed
                .markers
                .iter()
                .find(|marker| marker.marker == kind)
                .unwrap()
                .offset
        };
        let cod = offset(codestream::Marker::Cod);
        let coc = offset(codestream::Marker::Coc);
        let siz = offset(codestream::Marker::Siz);
        let cap = offset(codestream::Marker::Cap);
        let qcc = parsed
            .markers
            .iter()
            .rfind(|marker| marker.marker == codestream::Marker::Qcc)
            .unwrap()
            .offset;
        let mut rejected = Vec::new();
        for (offset, value) in [
            (cod + 5, 0),
            (cod + 7, 31),
            (cod + 8, 1),
            (coc + 6, 5),
            (coc + 10, 0),
            (coc + 11, 0x66),
            (siz + 41, 2),
            (cap + 9, 11),
            (qcc + 5, 0x43),
        ] {
            let mut changed = input.clone();
            changed[offset] = value;
            rejected.push(changed);
        }
        let tile = parsed.tiles[0];
        let start = tile.payload_offset.unwrap();
        let end = start + tile.payload_len.unwrap();
        let mut late = input.clone();
        late[end - 1] = 0;
        rejected.push(late);
        let mut oversized = input.clone();
        for offset in [siz + 6, siz + 10, siz + 22, siz + 26] {
            oversized[offset..offset + 4].copy_from_slice(&32768_u32.to_be_bytes());
        }
        rejected.push(oversized);
        // Uniform SIZ presentation makes a valid JPH shell possible; it does
        // not grant this raw-only partial route to the container.
        let mut uniform = input.clone();
        uniform[siz + 43] = 0x8b;
        uniform[siz + 46] = 0x8b;
        let uniform_metadata = inspect(&uniform, &InspectOptions::default()).unwrap();
        let mut jph = Vec::new();
        write_jph_encode_output(uniform_metadata.image.as_ref().unwrap(), &uniform, &mut jph)
            .unwrap();
        rejected.push(jph);
        for bytes in rejected {
            assert!(decode_partial_info(&bytes, &request).is_err());
            assert!(decode_partial_component_info(&bytes, &request).is_err());
            assert!(decode_partial(&bytes, &request).is_err());
            caller.fill(0xa6);
            let mut planes = [PlaneMut::new(&mut caller, 3, 4, 10, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&bytes, &mut target, &request).is_err());
            assert!(caller.iter().all(|&value| value == 0xa6));
        }
        // Locate the next independently framed packet. Corrupt only the end
        // of the first cleanup body, preserving the complete packet grammar.
        let next = input[start + 6..end]
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x91])
            .unwrap()
            + start
            + 6;
        let mut entropy = input.clone();
        entropy[next - 2] &= 0xf0;
        entropy[next - 1] = 0;
        assert_eq!(decode_partial_info(&entropy, &request).unwrap(), info);
        caller.fill(0xa6);
        let mut planes = [PlaneMut::new(&mut caller, 3, 4, 10, info.sample_format).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&entropy, &mut target, &request).is_err());
        assert!(caller.iter().all(|&value| value == 0xa6));
        // The general Part 1 path serves some raw codestream neighbours that the
        // native routes decline; every other neighbour stays refused.
        let mut served = Vec::new();
        for (index, neighbour) in [
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 4 },
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..request.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..request.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..request.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..request.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                ..request.clone()
            },
        ]
        .into_iter()
        .enumerate()
        {
            if general_part1_serves_partial(&input, &neighbour) {
                served.push(index);
                continue;
            }
            assert!(decode_partial_info(&input, &neighbour).is_err());
            assert!(decode_partial(&input, &neighbour).is_err());
        }
        assert_eq!(served, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn six_level_reduced_public_routes_and_container_boundary_are_atomic() {
        let input =
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(145, 137).unwrap();
        let admitted = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 3 },
            ..options()
        };
        let info = decode_partial_info(&input, &admitted).unwrap();
        assert_eq!((info.width, info.height, info.components), (19, 18, 1));
        let owned = decode_partial(&input, &admitted).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(
            decode_partial_component_info(&input, &admitted).unwrap(),
            owned.component_info
        );
        let ImageData::Planes(ref expected) = owned.data else {
            panic!("expected planar output");
        };
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        // The general Part 1 path decodes the whole codestream, so support
        // classification reports it as supported, and the general
        // presentation renders it.
        assert!(matches!(metadata.support, SupportStatus::Supported));
        assert_general_presentation_renders(&input);
        let mut caller = vec![0xa6; 23 * 18];
        {
            let mut planes = [PlaneMut::new(&mut caller, 19, 18, 23, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_partial_into(&input, &mut target, &admitted).unwrap();
        }
        for (row, expected) in expected[0].as_chunks::<19>().0.iter().enumerate() {
            assert_eq!(&caller[row * 23..row * 23 + 19], expected);
            assert!(
                caller[row * 23 + 19..(row + 1) * 23]
                    .iter()
                    .all(|value| *value == 0xa6)
            );
        }
        let mut jph = Vec::new();
        write_jph_encode_output(metadata.image.as_ref().unwrap(), &input, &mut jph).unwrap();
        let parsed = codestream::parse(&input).unwrap();
        let marker = |wanted| {
            parsed
                .markers
                .iter()
                .find(|marker| marker.marker == wanted)
                .unwrap()
                .offset
        };
        let cod = marker(codestream::Marker::Cod);
        let siz = marker(codestream::Marker::Siz);
        let qcc = marker(codestream::Marker::Qcc);
        let mut rejected_inputs = vec![jph];
        for (offset, value) in [
            (cod + 5, 0),
            (cod + 7, 19),
            (cod + 8, 0),
            (cod + 14, 0x66),
            (siz + 40, 8),
            (siz + 41, 2),
            (qcc + 5, 0x43),
        ] {
            let mut changed = input.clone();
            changed[offset] = value;
            rejected_inputs.push(changed);
        }
        let tile = parsed.tiles[0];
        let mut late = input.clone();
        late[tile.payload_offset.unwrap() + tile.payload_len.unwrap() - 1] = 0xff;
        rejected_inputs.push(late);
        let mut oversized = input.clone();
        for offset in [siz + 6, siz + 10, siz + 22, siz + 26] {
            oversized[offset..offset + 4].copy_from_slice(&32768_u32.to_be_bytes());
        }
        rejected_inputs.push(oversized);
        for bytes in rejected_inputs {
            assert!(decode_partial_info(&bytes, &admitted).is_err());
            assert!(decode_partial_component_info(&bytes, &admitted).is_err());
            assert!(decode_partial(&bytes, &admitted).is_err());
            caller.fill(0xa6);
            let mut planes = [PlaneMut::new(&mut caller, 19, 18, 23, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&bytes, &mut target, &admitted).is_err());
            assert!(caller.iter().all(|value| *value == 0xa6));
        }
        // The general Part 1 path serves some raw codestream neighbours that the
        // native routes decline; every other neighbour stays refused.
        let mut served = Vec::new();
        for (index, request) in [
            options(),
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 4 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(20),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                ..admitted.clone()
            },
        ]
        .into_iter()
        .enumerate()
        {
            if general_part1_serves_partial(&input, &request) {
                served.push(index);
                continue;
            }
            assert!(decode_partial_info(&input, &request).is_err());
            assert!(decode_partial(&input, &request).is_err());
        }
        assert_eq!(served, [1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn scalar_derived_reduced_public_routes_and_failures_are_atomic() {
        let input =
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(65, 97).unwrap();
        let request = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 3 },
            ..options()
        };
        let info = decode_partial_info(&input, &request).unwrap();
        assert_eq!(
            (info.width, info.height, info.components, info.sample_format),
            (9, 13, 1, SampleFormat::U8)
        );
        let owned = decode_partial(&input, &request).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(
            decode_partial_component_info(&input, &request).unwrap(),
            owned.component_info
        );
        let ImageData::Planes(expected) = owned.data else {
            panic!("expected planar output");
        };
        let mut caller = vec![0xa6; 12 * 13];
        {
            let mut planes = [PlaneMut::new(&mut caller, 9, 13, 12, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_partial_into(&input, &mut target, &request).unwrap();
        }
        for (row, expected) in expected[0].as_chunks::<9>().0.iter().enumerate() {
            assert_eq!(&caller[row * 12..row * 12 + 9], expected);
            assert!(
                caller[row * 12 + 9..(row + 1) * 12]
                    .iter()
                    .all(|&value| value == 0xa6)
            );
        }
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        // The general Part 1 path decodes the whole codestream in component
        // mode, so support classification reports it as supported.
        assert!(matches!(metadata.support, SupportStatus::Supported));
        assert!(decode(&input, &DecodeOptions::default()).is_err());
        let parsed = codestream::parse(&input).unwrap();
        let offset = |kind| {
            parsed
                .markers
                .iter()
                .find(|m| m.marker == kind)
                .unwrap()
                .offset
        };
        let cod = offset(codestream::Marker::Cod);
        let coc = offset(codestream::Marker::Coc);
        let siz = offset(codestream::Marker::Siz);
        let cap = offset(codestream::Marker::Cap);
        let qcc = parsed
            .markers
            .iter()
            .rfind(|m| m.marker == codestream::Marker::Qcc)
            .unwrap()
            .offset;
        let mut rejected = Vec::new();
        for (offset, value) in [
            (cod + 5, 4),
            (cod + 7, 8),
            (cod + 8, 1),
            (cod + 4, 2),
            (cod + 4, 4), // Inline SOP/EPH are not admitted here.
            (coc + 6, 5),
            (coc + 10, 1),
            (coc + 11, 0x66),
            (siz + 41, 2),
            (siz + 47, 1),
            (siz + 40, 0x87),
            (cap + 9, 0x2b),
            (cap + 8, 0x40),
            (qcc + 5, 0x63),
        ] {
            let mut changed = input.clone();
            changed[offset] = value;
            rejected.push(changed);
        }
        let tile = parsed.tiles[0];
        let start = tile.payload_offset.unwrap();
        let end = start + tile.payload_len.unwrap();
        let mut late = input.clone();
        late[end - 1] = 0xff;
        rejected.push(late);
        let mut oversized = input.clone();
        for offset in [siz + 6, siz + 10, siz + 22, siz + 26] {
            oversized[offset..offset + 4].copy_from_slice(&32768_u32.to_be_bytes());
        }
        rejected.push(oversized);
        // A valid JPH wrapper does not grant a raw-only partial route.
        let mut jph = Vec::new();
        write_jph_encode_output(metadata.image.as_ref().unwrap(), &input, &mut jph).unwrap();
        rejected.push(jph);
        // Main ROI and an otherwise identical tile coding override are out of
        // scope independently of whether their selected pixels would differ.
        let sot = offset(codestream::Marker::Sot);
        let mut roi = input.clone();
        roi.splice(sot..sot, [0xff, 0x5e, 0, 5, 0, 0, 1]);
        rejected.push(roi);
        let mut tile_style = input.clone();
        let cod_length = usize::from(u16::from_be_bytes([input[cod + 2], input[cod + 3]])) + 2;
        tile_style.splice(
            start - 2..start - 2,
            input[cod..cod + cod_length].iter().copied(),
        );
        let length =
            u32::from_be_bytes(input[sot + 6..sot + 10].try_into().unwrap()) + cod_length as u32;
        tile_style[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
        rejected.push(tile_style);
        for bytes in rejected {
            assert!(decode_partial_info(&bytes, &request).is_err());
            assert!(decode_partial_component_info(&bytes, &request).is_err());
            assert!(decode_partial(&bytes, &request).is_err());
            caller.fill(0xa6);
            let mut planes = [PlaneMut::new(&mut caller, 9, 13, 12, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&bytes, &mut target, &request).is_err());
            assert!(caller.iter().all(|&value| value == 0xa6));
        }
        // This authored fixture's first packet is one cleanup-coded LL block.
        // Locate its complete extent with the existing single-block parser;
        // no entropy-body assumptions or golden fixture bytes are needed.
        let first_packet_end = (1..128)
            .find(|&len| {
                codestream::parse_no_decomp_lrcp_packet(&input[start..start + len]).is_ok()
            })
            .unwrap()
            + start;
        let mut entropy = input.clone();
        entropy[first_packet_end - 2] &= 0xf0;
        entropy[first_packet_end - 1] = 0;
        assert_eq!(decode_partial_info(&entropy, &request).unwrap(), info);
        assert!(decode_partial(&entropy, &request).is_err());
        caller.fill(0xa6);
        let mut planes = [PlaneMut::new(&mut caller, 9, 13, 12, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&entropy, &mut target, &request).is_err());
        assert!(caller.iter().all(|&value| value == 0xa6));
        // The general Part 1 path serves some raw codestream neighbours that the
        // native routes decline; every other neighbour stays refused.
        let mut served = Vec::new();
        for (index, neighbour) in [
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                ..request.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 5 },
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..request.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..request.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..request.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..request.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                ..request.clone()
            },
        ]
        .into_iter()
        .enumerate()
        {
            if general_part1_serves_partial(&input, &neighbour) {
                served.push(index);
                continue;
            }
            assert!(decode_partial_info(&input, &neighbour).is_err());
            assert!(decode_partial(&input, &neighbour).is_err());
        }
        assert_eq!(served, [2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn reduced_roi_public_routes_and_failures_are_atomic() {
        let input = codestream::encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
        let request = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 3 },
            ..options()
        };
        let info = decode_partial_info(&input, &request).unwrap();
        let format = SampleFormat::with_byte_order(12, false, Some(SampleEndian::Little)).unwrap();
        assert_eq!(
            (info.width, info.height, info.components, info.sample_format),
            (9, 13, 1, format)
        );
        let owned = decode_partial(&input, &request).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(
            decode_partial_component_info(&input, &request).unwrap(),
            owned.component_info
        );
        let ImageData::Planes(expected) = owned.data else {
            panic!("expected planar output");
        };
        let mut caller = vec![0xa6; 24 * 13];
        {
            let mut planes = [PlaneMut::new(&mut caller, 9, 13, 24, format).unwrap()];
            decode_partial_into(
                &input,
                &mut ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                },
                &request,
            )
            .unwrap();
        }
        for (row, wanted) in expected[0].as_chunks::<18>().0.iter().enumerate() {
            assert_eq!(&caller[row * 24..row * 24 + 18], wanted);
            assert!(
                caller[row * 24 + 18..(row + 1) * 24]
                    .iter()
                    .all(|&v| v == 0xa6)
            );
        }
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        // The general Part 1 path decodes the whole codestream in component
        // mode, so support classification reports it as supported.
        assert!(matches!(metadata.support, SupportStatus::Supported));
        assert!(decode(&input, &DecodeOptions::default()).is_err());
        let c = codestream::parse(&input).unwrap();
        let at = |kind| c.markers.iter().find(|m| m.marker == kind).unwrap().offset;
        let mut rejected = Vec::new();
        for (offset, value) in [
            (at(codestream::Marker::Qcc) + 5, 0x63),
            (at(codestream::Marker::Rgn) + 4, 1),
            (at(codestream::Marker::Cod) + 5, 3),
        ] {
            let mut b = input.clone();
            b[offset] = value;
            rejected.push(b);
        }
        let mut late = input.clone();
        let end = late.len() - 3;
        late[end] = 0xff;
        rejected.push(late);
        let mut huge = input.clone();
        let siz = at(codestream::Marker::Siz);
        for offset in [siz + 6, siz + 10, siz + 22, siz + 26] {
            huge[offset..offset + 4].copy_from_slice(&32768_u32.to_be_bytes());
        }
        rejected.push(huge);
        let mut jph = Vec::new();
        write_jph_encode_output(metadata.image.as_ref().unwrap(), &input, &mut jph).unwrap();
        rejected.push(jph);
        for bytes in rejected {
            assert!(decode_partial_info(&bytes, &request).is_err());
            assert!(decode_partial_component_info(&bytes, &request).is_err());
            assert!(decode_partial(&bytes, &request).is_err());
            caller.fill(0xa6);
            let mut planes = [PlaneMut::new(&mut caller, 9, 13, 24, format).unwrap()];
            assert!(
                decode_partial_into(
                    &bytes,
                    &mut ImageViewMut::Planar {
                        info: &info,
                        planes: &mut planes
                    },
                    &request
                )
                .is_err()
            );
            assert!(caller.iter().all(|&v| v == 0xa6));
        }
        let start = c.tiles[0].payload_offset.unwrap();
        let first_end = (1..128)
            .find(|&len| {
                codestream::parse_no_decomp_lrcp_packet(&input[start..start + len]).is_ok()
            })
            .unwrap()
            + start;
        let mut entropy = input.clone();
        entropy[first_end - 2] &= 0xf0;
        entropy[first_end - 1] = 0;
        assert_eq!(decode_partial_info(&entropy, &request).unwrap(), info);
        assert!(decode_partial(&entropy, &request).is_err());
        caller.fill(0xa6);
        let mut planes = [PlaneMut::new(&mut caller, 9, 13, 24, format).unwrap()];
        assert!(
            decode_partial_into(
                &entropy,
                &mut ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes
                },
                &request
            )
            .is_err()
        );
        assert!(caller.iter().all(|&v| v == 0xa6));
        // The general Part 1 path serves some raw codestream neighbours that the
        // native routes decline; every other neighbour stays refused.
        let mut served = Vec::new();
        let mut refused_data = Vec::new();
        for (index, neighbour) in [
            PartialDecodeOptions {
                resolution: ResolutionLevel::Full,
                ..request.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..request.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..request.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..request.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..request.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..request.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                ..request.clone()
            },
        ]
        .into_iter()
        .enumerate()
        {
            if general_part1_serves_partial(&input, &neighbour) {
                served.push(index);
                continue;
            }
            if general_part1_refuses_partial_data(&input, &neighbour) {
                refused_data.push(index);
                continue;
            }
            assert!(decode_partial_info(&input, &neighbour).is_err());
            assert!(decode_partial(&input, &neighbour).is_err());
        }
        assert_eq!((served, refused_data), (vec![0, 3, 4, 5, 6, 7], vec![2]));
        let multiple = codestream::encode_htj2k_reduced_roi_multiple_set_test_fixture().unwrap();
        let parsed = codestream::parse(&multiple).unwrap();
        let cap = parsed
            .markers
            .iter()
            .find(|m| m.marker == codestream::Marker::Cap)
            .unwrap()
            .offset;
        for bound in [0x2a, 0x2b] {
            let mut b = multiple.clone();
            b[cap + 9] = bound;
            assert!(matches!(
                inspect(&b, &InspectOptions::default()),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial_info(&b, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial_component_info(&b, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial(&b, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            caller.fill(0xa6);
            let mut planes = [PlaneMut::new(&mut caller, 9, 13, 24, format).unwrap()];
            assert!(
                decode_partial_into(
                    &b,
                    &mut ImageViewMut::Planar {
                        info: &info,
                        planes: &mut planes
                    },
                    &request
                )
                .is_err()
            );
            assert!(caller.iter().all(|&v| v == 0xa6));
        }
    }

    #[test]
    fn public_irreversible_mct_cross_envelope_fails_atomically() {
        let mut input = irreversible_fixture();
        let options = options();
        let valid_info = decode_partial_info(&input, &options).unwrap();
        let cod = codestream::parse(&input)
            .unwrap()
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Cod)
            .unwrap()
            .offset;
        input[cod + 8] = 1;
        assert!(decode_partial_info(&input, &options).is_err());
        assert!(decode_partial_component_info(&input, &options).is_err());
        assert!(decode_partial(&input, &options).is_err());

        let mut caller = vec![0x6d_u8; 5 * 10];
        let mut planes = [PlaneMut::new(&mut caller, 5, 10, 5, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &valid_info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&input, &mut target, &options).is_err());
        assert!(caller.iter().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn six_level_reduced_entropy_failure_preserves_caller_plane() {
        let mut input =
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(17, 37).unwrap();
        let request = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 3 },
            ..options()
        };
        let info = decode_partial_info(&input, &request).unwrap();
        let parsed = codestream::parse(&input).unwrap();
        let tile = parsed.tiles[0];
        let start = tile.payload_offset.unwrap();
        let blocks = codestream::parse_default_precinct_lrcp_packets(
            &input,
            &parsed,
            codestream::TileRect {
                tile_index: 0,
                tile_x: 0,
                tile_y: 0,
                x: 0,
                y: 0,
                width: 17,
                height: 37,
            },
            &input[start..start + tile.payload_len.unwrap()],
        )
        .unwrap();
        let selected = blocks
            .iter()
            .find(|block| block.component_index == 0 && block.codeword_len >= 2)
            .unwrap();
        let end = start + selected.payload_offset + selected.codeword_len;
        input[end - 2] &= 0xf0;
        input[end - 1] = 0;
        assert_eq!(decode_partial_info(&input, &request).unwrap(), info);
        assert!(decode_partial(&input, &request).is_err());
        let mut caller = vec![0x7e; 15];
        let mut planes = [PlaneMut::new(&mut caller, 3, 5, 3, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&input, &mut target, &request).is_err());
        assert!(caller.iter().all(|value| *value == 0x7e));
    }

    #[test]
    fn public_irreversible_malformed_qcd_preserves_caller_plane() {
        let mut input = irreversible_fixture();
        let options = options();
        let valid_info = decode_partial_info(&input, &options).unwrap();
        let qcd = codestream::parse(&input)
            .unwrap()
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Qcd)
            .unwrap()
            .offset;
        input[qcd + 4] = (input[qcd + 4] & !0x1f) | 3;
        assert!(decode_partial_info(&input, &options).is_err());
        assert!(decode_partial_component_info(&input, &options).is_err());
        assert!(decode_partial(&input, &options).is_err());

        let mut caller = vec![0x6d_u8; 5 * 10];
        let mut planes = [PlaneMut::new(&mut caller, 5, 10, 5, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &valid_info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&input, &mut target, &options).is_err());
        assert!(caller.iter().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn nearby_requests_fail_closed_and_caller_output_is_atomic() {
        let input = fixture();
        let admitted = options();
        let rejected = [
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Full,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 49,
                    height: 49,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
        ];
        // The general Part 1 path serves some raw codestream neighbours that the
        // native routes decline; every other neighbour stays refused.
        let mut served = Vec::new();
        for (index, request) in rejected.into_iter().enumerate() {
            if general_part1_serves_partial(&input, &request) {
                served.push(index);
                continue;
            }
            assert!(
                decode_partial(&input, &request).is_err(),
                "nearby request was admitted"
            );
            assert!(decode_partial_info(&input, &request).is_err());
        }
        assert_eq!(served, [0, 1, 2, 3, 4, 5, 6, 7]);

        let marker_offset = |bytes: &[u8], marker: codestream::Marker| {
            codestream::parse(bytes)
                .unwrap()
                .markers
                .iter()
                .find(|segment| segment.marker == marker)
                .unwrap()
                .offset
        };
        let siz = marker_offset(&input, codestream::Marker::Siz);
        let cod = marker_offset(&input, codestream::Marker::Cod);
        let mut wrong_depth = input.clone();
        wrong_depth[siz + 40] = 8;
        let mut wrong_sampling = input.clone();
        wrong_sampling[siz + 44] = 2;
        let mut no_mct = input.clone();
        no_mct[cod + 8] = 0;
        let mut four_levels = input.clone();
        four_levels[cod + 9] = 4;
        for nearby_input in [wrong_depth, wrong_sampling, no_mct, four_levels] {
            assert!(decode_partial_info(&nearby_input, &admitted).is_err());
            assert!(decode_partial(&nearby_input, &admitted).is_err());
        }

        let mut htmix = input.clone();
        let cap = marker_offset(&htmix, codestream::Marker::Cap);
        htmix[cap + 8..cap + 10].copy_from_slice(&0xc000_u16.to_be_bytes());
        let cod = marker_offset(&htmix, codestream::Marker::Cod);
        htmix[cod + 12] = 0xc0;
        assert!(decode_partial_info(&htmix, &admitted).is_err());
        assert!(decode_partial(&htmix, &admitted).is_err());

        let mut roi = input.clone();
        let cap = marker_offset(&roi, codestream::Marker::Cap);
        roi[cap + 8..cap + 10].copy_from_slice(&0x1000_u16.to_be_bytes());
        let sot = marker_offset(&roi, codestream::Marker::Sot);
        roi.splice(sot..sot, [0xff, 0x5e, 0, 5, 0, 0, 1]);
        assert!(decode_partial_info(&roi, &admitted).is_err());
        assert!(decode_partial(&roi, &admitted).is_err());

        let info = decode_partial_info(&input, &admitted).unwrap();
        let mut caller = vec![0x6d_u8; 13 * 13];
        let wrong_info = ImageInfo {
            width: 12,
            ..info.clone()
        };
        {
            let mut planes = [PlaneMut::new(&mut caller, 13, 13, 13, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &wrong_info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&input, &mut target, &admitted).is_err());
        }
        assert!(caller.iter().all(|sample| *sample == 0x6d));

        let parsed = codestream::parse(&input).unwrap();
        let tile = parsed.tiles[0];
        let payload_offset = tile.payload_offset.unwrap();
        let payload_len = tile.payload_len.unwrap();
        let tile_rect = codestream::TileRect {
            tile_index: 0,
            tile_x: 0,
            tile_y: 0,
            x: 0,
            y: 0,
            width: 49,
            height: 49,
        };
        let contributions = codestream::parse_default_precinct_lrcp_packets(
            &input,
            &parsed,
            tile_rect,
            &input[payload_offset..payload_offset + payload_len],
        )
        .unwrap();
        let contribution = contributions
            .iter()
            .find(|contribution| {
                contribution.component_index == 0
                    && contribution.resolution <= 3
                    && contribution.coding_passes == 1
                    && contribution.codeword_len >= 2
            })
            .unwrap();
        let cleanup_end = payload_offset + contribution.payload_offset + contribution.codeword_len;
        let mut reconstruction_failure = input.clone();
        reconstruction_failure[cleanup_end - 2] &= 0xf0;
        reconstruction_failure[cleanup_end - 1] = 0;
        assert!(
            codestream::prepare_htj2k_reduced_component_decode(
                &reconstruction_failure,
                codestream::Htj2kReducedComponentDecodeRequest {
                    component_index: 0,
                    discard_levels: 2,
                },
            )
            .unwrap()
            .is_some()
        );
        assert_eq!(
            decode_partial_info(&reconstruction_failure, &admitted).unwrap(),
            info
        );
        {
            let mut planes = [PlaneMut::new(&mut caller, 13, 13, 13, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&reconstruction_failure, &mut target, &admitted).is_err());
        }
        assert!(caller.iter().all(|sample| *sample == 0x6d));

        let mut packet_contradiction = input.clone();
        let sod = packet_contradiction
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x93])
            .unwrap();
        packet_contradiction[sod + 2] ^= 0x40;
        codestream::parse(&packet_contradiction).unwrap();
        assert!(
            codestream::prepare_htj2k_reduced_component_decode(
                &packet_contradiction,
                codestream::Htj2kReducedComponentDecodeRequest {
                    component_index: 0,
                    discard_levels: 2,
                },
            )
            .is_err()
        );
        assert!(decode_partial_info(&packet_contradiction, &admitted).is_err());
        assert!(decode_partial_component_info(&packet_contradiction, &admitted).is_err());
        {
            let mut planes = [PlaneMut::new(&mut caller, 13, 13, 13, SampleFormat::U8).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&packet_contradiction, &mut target, &admitted).is_err());
        }
        assert!(caller.iter().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn oversized_reduced_geometry_fails_before_metadata_packet_state_or_allocation() {
        let input =
            codestream::encode_htj2k_reduced_component_empty_packet_test_fixture(32_768, 32_768)
                .unwrap();
        assert!(input.len() < 1024);
        let options = options();
        assert!(matches!(
            decode_partial_info(&input, &options),
            Err(J2kError::Unsupported { .. })
        ));
        assert!(matches!(
            decode_partial_component_info(&input, &options),
            Err(J2kError::Unsupported { .. })
        ));
        assert!(matches!(
            decode_partial(&input, &options),
            Err(J2kError::Unsupported { .. })
        ));

        let info = ImageInfo::new(
            1,
            1,
            1,
            SampleFormat::U8,
            ColorModel::Unknown,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut caller = [0x6d_u8];
        let mut planes = [PlaneMut::new(&mut caller, 1, 1, 1, SampleFormat::U8).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(matches!(
            decode_partial_into(&input, &mut target, &options),
            Err(J2kError::Unsupported { .. })
        ));
        assert_eq!(caller, [0x6d]);
    }

    /// The HT reduced branches return component zero before any inverse
    /// component transformation, so a codestream-domain request is served
    /// exactly as the image-domain one.
    #[test]
    fn reduced_component_request_serves_both_component_domains() {
        for input in [fixture(), irreversible_fixture()] {
            let image_domain = options();
            let mut codestream_domain = options();
            codestream_domain.component_domain = ComponentDomain::Codestream;
            assert!(is_htj2k_reduced_component_request(&image_domain));
            assert!(is_htj2k_reduced_component_request(&codestream_domain));
            let expected = decode_partial(&input, &image_domain).unwrap();
            assert_eq!(
                decode_partial_info(&input, &codestream_domain).unwrap(),
                expected.info
            );
            assert_eq!(
                decode_partial_component_info(&input, &codestream_domain).unwrap(),
                expected.component_info
            );
            assert_eq!(
                decode_partial(&input, &codestream_domain).unwrap(),
                expected
            );
        }
    }

    /// The codestream component-zero route mirrors only the full-decode
    /// branches that return component zero before the inverse component
    /// transformation: it declines inputs whose full decode neither mirrored
    /// branch serves, such as the lossless HT branch's.
    #[test]
    fn codestream_component_zero_route_declines_lossy_and_lossless_full_decodes() {
        let mut request = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        };
        request.component_domain = ComponentDomain::Codestream;
        assert!(is_htj2k_codestream_component_zero_request(&request));
        let full = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let every_component = DecodeOptions {
            requested_components: ComponentSelection::All,
            ..full.clone()
        };
        let lossless = lossless_fixture();
        assert_eq!(
            decode_with_route(&lossless, &every_component).unwrap().1,
            DecodeRoute::AlgorithmicHtj2k
        );
        let [lossy, _] = lossy_fixtures();
        assert!(codestream::ht_lossy::is_profile(
            &lossy,
            &codestream::parse(&lossy).unwrap()
        ));
        assert_eq!(
            decode_with_route(&lossy, &every_component).unwrap().1,
            DecodeRoute::AlgorithmicHtj2k
        );
        for input in [lossless, lossy, fixture(), irreversible_fixture()] {
            // Neither mirrored branch serves the full decode.
            assert!(ht_high_component::prepare(&input, &full).unwrap().is_none());
            assert!(
                ht_high_component::prepare(&input, &every_component)
                    .unwrap()
                    .is_none()
            );
            assert!(
                codestream::prepare_htj2k_native_component_grid_decode(&input)
                    .unwrap()
                    .is_none()
            );
            assert!(
                prepare_htj2k_codestream_component_zero_target(&input, &request)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                decode_partial_info(&input, &request).map_err(|error| alloc::format!("{error:?}")),
                decode_partial(&input, &request)
                    .map(|image| image.info)
                    .map_err(|error| alloc::format!("{error:?}"))
            );
        }
    }

    /// The description and the work plan of an HT partial request follow its
    /// decode: each succeeds exactly when the decode does, with the decode's
    /// size and component count (or, for a crop over a full decode, that full
    /// decode), across the HT reduced, lossless and lossy routes and a JPH
    /// file.
    #[test]
    fn ht_partial_descriptions_and_work_plans_follow_decode() {
        let [lossy, lossy_jph] = lossy_fixtures();
        // A lossy 16-bit greyscale codestream, which the lossy HT spatial
        // region route serves.
        let (width, height) = (64_u32, 48_u32);
        let greyscale = (0..width * height)
            .flat_map(|index| {
                u16::try_from((index % width * 997 + index / width * 331) % 65_521)
                    .unwrap()
                    .to_le_bytes()
            })
            .collect::<Vec<_>>();
        let greyscale_info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U16_LE,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let lossy_greyscale = encode_htj2k_lossy(
            ImageView::Planar {
                info: &greyscale_info,
                planes: &[Plane::new(
                    &greyscale,
                    width,
                    height,
                    width as usize * 2,
                    SampleFormat::U16_LE,
                )
                .unwrap()],
            },
            &Htj2kLossyEncodeOptions {
                bits_per_pixel: 2.0,
            },
        )
        .unwrap();
        let inputs = [
            ("reduced reversible", fixture()),
            ("reduced irreversible", irreversible_fixture()),
            ("lossless", lossless_fixture()),
            ("lossy", lossy),
            ("lossy JPH", lossy_jph),
            ("lossy greyscale", lossy_greyscale),
            (
                "ROI window",
                codestream::encode_htj2k_roi_window_test_fixture(259, 263, 4, true, 7, 4).unwrap(),
            ),
            (
                "high component",
                codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap(),
            ),
        ];
        // Requests each HT partial route describes, in the order
        // htj2k_partial_target_info tries them.
        let mut described = [0_usize; 4];
        let mut failures = Vec::new();
        for (name, input) in &inputs {
            for region in [
                None,
                Some(Region {
                    x: 8,
                    y: 4,
                    width: 24,
                    height: 20,
                }),
            ] {
                for discard_levels in [0_u8, 1, 2] {
                    for components in [
                        ComponentSelection::All,
                        ComponentSelection::Indices(vec![0]),
                    ] {
                        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
                            let mut options = PartialDecodeOptions {
                                region,
                                resolution: if discard_levels == 0 {
                                    ResolutionLevel::Full
                                } else {
                                    ResolutionLevel::Reduced { discard_levels }
                                },
                                components: components.clone(),
                                ..PartialDecodeOptions::default()
                            };
                            options.component_domain = domain;
                            let routes = [
                                ht_roi::prepare(input, &options).is_ok_and(|route| route.is_some()),
                                prepare_lossy_ht_spatial_region_target(input, &options)
                                    .is_ok_and(|route| route.is_some()),
                                prepare_htj2k_reduced_component_target(input, &options)
                                    .is_ok_and(|route| route.is_some()),
                                prepare_htj2k_codestream_component_zero_target(input, &options)
                                    .is_ok_and(|route| route.is_some()),
                            ];
                            if let Some(route) = routes.iter().position(|served| *served) {
                                described[route] += 1;
                            }
                            let decoded = decode_partial(input, &options);
                            let info = decode_partial_info(input, &options);
                            let plan = plan_partial_decode_work(input, &options);
                            let agrees = match &decoded {
                                Ok(image) => {
                                    info.as_ref().ok() == Some(&image.info)
                                        && plan.as_ref().is_ok_and(|plan| {
                                            // A crop over a full decode plans
                                            // that full decode.
                                            plan.full_image_full_resolution_fallback
                                                || (
                                                    plan.selected_resolution.width,
                                                    plan.selected_resolution.height,
                                                    plan.selected_components.len(),
                                                ) == (
                                                    image.info.width,
                                                    image.info.height,
                                                    usize::from(image.info.components),
                                                )
                                        })
                                }
                                Err(_) => info.is_err() && plan.is_err(),
                            };
                            if !agrees {
                                failures.push(alloc::format!(
                                    "{name}, {options:?}: decode {:?}, info {info:?}, plan {:?}",
                                    decoded.as_ref().map(|image| &image.info),
                                    plan.as_ref().map(|plan| (
                                        &plan.selected_resolution,
                                        plan.full_image_full_resolution_fallback,
                                        &plan.selected_components,
                                        &plan.evidence
                                    ))
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(described.iter().all(|count| *count > 0), "{described:?}");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[cfg(test)]
mod jp2_header_validation_tests {
    use super::*;

    fn codestream(components: usize) -> Vec<u8> {
        let samples = (0..15)
            .map(|index| u8::try_from(index * 13 + 7).unwrap())
            .collect::<Vec<_>>();
        let planes = (0..components)
            .map(|_| samples.as_slice())
            .collect::<Vec<_>>();
        codestream::encode_planar_u8_no_decomp_test_fixture(5, 3, &planes).unwrap()
    }

    fn wrap_container(
        kind: container::ContainerKind,
        codestream: &[u8],
        width: u32,
        height: u32,
        components: u16,
        bpc: u8,
        bpcc: Option<&[u8]>,
    ) -> Vec<u8> {
        let mut output = Vec::new();
        container::write_signature_box(&mut output).unwrap();
        container::write_file_type_box(&mut output, kind, 0, &[]).unwrap();
        let mut children = Vec::new();
        container::write_image_header_box(
            &mut children,
            container::ImageHeaderBox {
                width,
                height,
                components,
                bits_per_component: bpc,
                compression_type: 7,
                unknown_color_space: false,
                intellectual_property: false,
            },
        )
        .unwrap();
        if let Some(entries) = bpcc {
            container::write_box(&mut children, container::boxes::BITS_PER_COMPONENT, entries)
                .unwrap();
        }
        container::write_color_specification_box(
            &mut children,
            container::ColorSpecificationBox {
                method: container::ColorSpecificationMethod::Enumerated,
                precedence: 0,
                approximation: 0,
                enumerated_color_space: Some(if components == 1 {
                    container::EnumeratedColorSpace::Greyscale
                } else {
                    container::EnumeratedColorSpace::SRgb
                }),
            },
        )
        .unwrap();
        container::write_jp2_header_box(&mut output, &children).unwrap();
        container::write_contiguous_codestream_box(&mut output, codestream).unwrap();
        output
    }

    fn wrap_jp2(
        codestream: &[u8],
        width: u32,
        height: u32,
        components: u16,
        bpc: u8,
        bpcc: Option<&[u8]>,
    ) -> Vec<u8> {
        wrap_container(
            container::ContainerKind::Jp2,
            codestream,
            width,
            height,
            components,
            bpc,
            bpcc,
        )
    }

    fn wrap_jph(
        codestream: &[u8],
        width: u32,
        height: u32,
        components: u16,
        bpc: u8,
        bpcc: Option<&[u8]>,
    ) -> Vec<u8> {
        wrap_container(
            container::ContainerKind::Jph,
            codestream,
            width,
            height,
            components,
            bpc,
            bpcc,
        )
    }

    fn marker_offset(input: &[u8], marker: [u8; 2]) -> usize {
        input.windows(2).position(|bytes| bytes == marker).unwrap()
    }

    fn box_offset(input: &[u8], box_type: container::FourCc) -> usize {
        input
            .windows(4)
            .position(|bytes| bytes == box_type.as_bytes())
            .unwrap()
            - 4
    }

    fn append_jp2_header_child(input: &mut Vec<u8>, child: Vec<u8>) {
        let jp2c = box_offset(input, container::boxes::CONTIGUOUS_CODESTREAM);
        let jp2h = box_offset(input, container::boxes::JP2_HEADER);
        let old_len = u32::from_be_bytes(input[jp2h..jp2h + 4].try_into().unwrap());
        input[jp2h..jp2h + 4]
            .copy_from_slice(&(old_len + u32::try_from(child.len()).unwrap()).to_be_bytes());
        input.splice(jp2c..jp2c, child);
    }

    fn set_first_colour(input: &mut [u8], method: u8, enumerated: Option<u32>) {
        let colr = box_offset(input, container::boxes::COLOR_SPECIFICATION);
        input[colr + 8] = method;
        if let Some(value) = enumerated {
            input[colr + 11..colr + 15].copy_from_slice(&value.to_be_bytes());
        }
    }

    fn colour_box(method: container::ColorSpecificationMethod, space: Option<u32>) -> Vec<u8> {
        let mut output = Vec::new();
        container::write_color_specification_box(
            &mut output,
            container::ColorSpecificationBox {
                method,
                precedence: 0,
                approximation: 0,
                enumerated_color_space: space.map(container::EnumeratedColorSpace::Unknown),
            },
        )
        .unwrap();
        output
    }

    fn presentation_box(box_type: container::FourCc, contents: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        container::write_box(&mut output, box_type, contents).unwrap();
        output
    }

    fn append_valid_optional_presentation(input: &mut Vec<u8>, first: container::FourCc) {
        let image_header = box_offset(input, container::boxes::IMAGE_HEADER);
        let components = u16::from_be_bytes(
            input[image_header + 16..image_header + 18]
                .try_into()
                .unwrap(),
        );
        let required_colours = if components == 1 { 1_u8 } else { 3 };
        let presentation_channels =
            required_colours + u8::from(first == container::boxes::CHANNEL_DEFINITION);
        let mut palette_payload = vec![0, 1, presentation_channels];
        palette_payload.extend(core::iter::repeat_n(7, usize::from(presentation_channels)));
        palette_payload.extend(core::iter::repeat_n(0, usize::from(presentation_channels)));
        let palette = presentation_box(container::boxes::PALETTE, &palette_payload);
        let mut mapping_payload = Vec::new();
        for column in 0..presentation_channels {
            mapping_payload.extend_from_slice(&[0, 0, 1, column]);
        }
        let mapping = presentation_box(container::boxes::COMPONENT_MAPPING, &mapping_payload);
        match first {
            container::boxes::PALETTE => {
                append_jp2_header_child(input, palette);
                append_jp2_header_child(input, mapping);
            }
            container::boxes::COMPONENT_MAPPING => {
                append_jp2_header_child(input, mapping);
                append_jp2_header_child(input, palette);
            }
            container::boxes::CHANNEL_DEFINITION => {
                let mut definition = Vec::new();
                definition.extend_from_slice(&u16::from(presentation_channels).to_be_bytes());
                for colour in 0..required_colours {
                    definition.extend_from_slice(&u16::from(colour).to_be_bytes());
                    definition.extend_from_slice(&0_u16.to_be_bytes());
                    definition.extend_from_slice(&u16::from(colour + 1).to_be_bytes());
                }
                definition.extend_from_slice(&u16::from(required_colours).to_be_bytes());
                definition.extend_from_slice(&1_u16.to_be_bytes());
                definition.extend_from_slice(&0_u16.to_be_bytes());
                append_jp2_header_child(
                    input,
                    presentation_box(container::boxes::CHANNEL_DEFINITION, &definition),
                );
                append_jp2_header_child(input, palette);
                append_jp2_header_child(input, mapping);
            }
            _ => panic!("not an optional presentation box"),
        }
    }

    fn planar_bytes(image: &Image) -> &[Vec<u8>] {
        let ImageData::Planes(planes) = &image.data else {
            panic!("expected planar image data");
        };
        planes
    }

    fn sycc_codestream(width: u32, height: u32, luma: &[u8], cb: &[u8], cr: &[u8]) -> Vec<u8> {
        codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            width,
            height,
            &[
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: luma,
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: cb,
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: cr,
                },
            ],
        )
        .unwrap()
    }

    fn sycc_two_decomp_codestream(
        width: u32,
        height: u32,
        luma: &[u8],
        cb: &[u8],
        cr: &[u8],
    ) -> Vec<u8> {
        codestream::encode_planar_u8_subsampled_two_decomp_test_fixture(
            width,
            height,
            &[
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: luma,
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: cb,
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: cr,
                },
            ],
        )
        .unwrap()
    }

    fn rendered_partial_fixture() -> (Vec<u8>, Vec<Vec<u8>>) {
        let width = 129_u32;
        let height = 65_u32;
        let chroma_width = width.div_ceil(2);
        let chroma_height = height.div_ceil(2);
        let mut luma = (0..width * height)
            .map(|sample| ((sample * sample * 17 + sample * 29 + 37) % 256) as u8)
            .collect::<Vec<_>>();
        let mut cb = (0..chroma_width * chroma_height)
            .map(|sample| ((sample * sample * 11 + sample * 47 + 19) % 256) as u8)
            .collect::<Vec<_>>();
        let mut cr = (0..chroma_width * chroma_height)
            .map(|sample| ((sample * sample * 23 + sample * 31 + 211) % 256) as u8)
            .collect::<Vec<_>>();
        for (samples, step) in [(&mut luma, 257_usize), (&mut cb, 67), (&mut cr, 71)] {
            for (anchor, value) in [0_u8, 255, 128].into_iter().enumerate() {
                for offset in (anchor..samples.len()).step_by(step) {
                    samples[offset] = value;
                }
            }
        }
        let expected = independent_sycc_oracle(width, height, &luma, &cb, &cr);
        let raw = sycc_two_decomp_codestream(width, height, &luma, &cb, &cr);
        (wrap_sycc_jp2(&raw, width, height), expected)
    }

    fn independent_sycc_oracle(
        width: u32,
        height: u32,
        luma: &[u8],
        cb: &[u8],
        cr: &[u8],
    ) -> Vec<Vec<u8>> {
        let chroma_width = usize::try_from(width.div_ceil(2)).unwrap();
        let mut output = [Vec::new(), Vec::new(), Vec::new()];
        for y in 0..usize::try_from(height).unwrap() {
            for x in 0..usize::try_from(width).unwrap() {
                let y_sample = f64::from(luma[y * usize::try_from(width).unwrap() + x]);
                let chroma = (y / 2) * chroma_width + x / 2;
                let cb_sample = f64::from(cb[chroma]) - 128.0;
                let cr_sample = f64::from(cr[chroma]) - 128.0;
                for (plane, value) in output.iter_mut().zip([
                    y_sample + 1.402 * cr_sample,
                    y_sample - 0.344_13 * cb_sample - 0.714_14 * cr_sample,
                    y_sample + 1.772 * cb_sample,
                ]) {
                    plane.push(value.round().clamp(0.0, 255.0) as u8);
                }
            }
        }
        output.into()
    }

    fn crop_rgb(planes: &[Vec<u8>], image_width: u32, region: Region) -> Vec<Vec<u8>> {
        planes
            .iter()
            .map(|plane| {
                (region.y..region.y + region.height)
                    .flat_map(|y| {
                        let start = usize::try_from(y * image_width + region.x).unwrap();
                        plane[start..start + usize::try_from(region.width).unwrap()]
                            .iter()
                            .copied()
                    })
                    .collect()
            })
            .collect()
    }

    fn rendered_partial_into_buffers(
        input: &[u8],
        options: &PartialDecodeOptions,
    ) -> (ImageInfo, Vec<Vec<u8>>) {
        let info = decode_rendered_partial_info(input, options).unwrap();
        let plane_len = usize::try_from(info.width * info.height).unwrap();
        let mut buffers = (0..3).map(|_| vec![0xa5; plane_len]).collect::<Vec<_>>();
        let mut planes = buffers
            .iter_mut()
            .map(|samples| {
                PlaneMut::new(
                    samples,
                    info.width,
                    info.height,
                    usize::try_from(info.width).unwrap(),
                    SampleFormat::U8,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_rendered_partial_into(input, &mut target, options).unwrap();
        (info, buffers)
    }

    fn high_precision_greyscale_codestream(bits_per_sample: u8) -> (Vec<u8>, Vec<u8>, Vec<u16>) {
        assert!((9..=16).contains(&bits_per_sample));
        let midpoint = 1_u16 << (bits_per_sample - 1);
        let maximum = if bits_per_sample == 16 {
            u16::MAX
        } else {
            (1_u16 << bits_per_sample) - 1
        };
        let boundary = [
            0,
            1,
            midpoint - 1,
            midpoint,
            midpoint + 1,
            maximum - 1,
            maximum,
        ];
        let values = boundary.into_iter().cycle().take(21).collect::<Vec<_>>();
        let encoder_shift = 1_i32 << 15;
        let declared_shift = 1_i32 << (bits_per_sample - 1);
        let stored = values
            .iter()
            .flat_map(|value| {
                u16::try_from(i32::from(*value) + encoder_shift - declared_shift)
                    .unwrap()
                    .to_le_bytes()
            })
            .collect::<Vec<_>>();
        let mut codestream =
            codestream::encode_grayscale_u16_le_no_decomp(codestream::GrayscaleU16LeEncode {
                width: 7,
                height: 3,
                samples: &stored,
                stride_bytes: 14,
            })
            .unwrap();
        let siz = marker_offset(&codestream, codestream::Marker::Siz.code().to_be_bytes());
        codestream[siz + 40] = bits_per_sample - 1;
        assert_eq!(
            codestream::parse(&codestream).unwrap().siz.components[0].bits_per_sample,
            bits_per_sample
        );
        let expected = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        (codestream, expected, values)
    }

    fn wrap_sycc_jp2(codestream: &[u8], width: u32, height: u32) -> Vec<u8> {
        let mut jp2 = wrap_jp2(codestream, width, height, 3, 7, None);
        set_first_colour(&mut jp2, 1, Some(18));
        jp2
    }

    fn insert_crg(codestream: &mut Vec<u8>, values: [u16; 6]) {
        let sot = marker_offset(codestream, codestream::Marker::Sot.code().to_be_bytes());
        let mut segment = codestream::Marker::Crg.code().to_be_bytes().to_vec();
        segment.extend_from_slice(&14_u16.to_be_bytes());
        for value in values {
            segment.extend_from_slice(&value.to_be_bytes());
        }
        codestream.splice(sot..sot, segment);
    }

    fn main_header_marker_segment(marker: codestream::Marker, data: &[u8]) -> Vec<u8> {
        let mut segment = marker.code().to_be_bytes().to_vec();
        segment.extend_from_slice(&u16::try_from(data.len() + 2).unwrap().to_be_bytes());
        segment.extend_from_slice(data);
        segment
    }

    fn sycc_marker_permutation(
        codestream: &[u8],
        marker: codestream::Marker,
        marker_data: &[u8],
        unsupported_before_crg: bool,
    ) -> Vec<u8> {
        let mut output = codestream.to_vec();
        let crg = main_header_marker_segment(codestream::Marker::Crg, &[0; 12]);
        let unsupported = main_header_marker_segment(marker, marker_data);
        let segments = if unsupported_before_crg {
            [unsupported, crg].concat()
        } else {
            [crg, unsupported].concat()
        };
        let sot = marker_offset(&output, codestream::Marker::Sot.code().to_be_bytes());
        output.splice(sot..sot, segments);
        output
    }

    fn optional_presentation_inputs(raw: &[u8], components: u16) -> Vec<Vec<u8>> {
        let mut inputs = Vec::new();
        for box_type in [
            container::boxes::PALETTE,
            container::boxes::COMPONENT_MAPPING,
            container::boxes::CHANNEL_DEFINITION,
        ] {
            let mut input = wrap_jp2(raw, 5, 3, components, 7, None);
            append_valid_optional_presentation(&mut input, box_type);
            inputs.push(input);
        }
        for (method, enumerated) in [
            (1, Some(18)),
            (2, None),
            (3, None),
            (4, None),
            (0, None),
            (1, Some(99)),
        ] {
            let mut input = wrap_jp2(raw, 5, 3, components, 7, None);
            set_first_colour(&mut input, method, enumerated);
            inputs.push(input);
        }
        inputs
    }

    fn planar_full_into(input: &[u8], info: &ImageInfo, options: &DecodeOptions) -> Vec<Vec<u8>> {
        let bytes_per_sample = usize::from(info.sample_format.bits_per_sample.div_ceil(8));
        let plane_len = usize::try_from(info.width * info.height).unwrap() * bytes_per_sample;
        let stride_bytes = usize::try_from(info.width).unwrap() * bytes_per_sample;
        let mut buffers = (0..info.components)
            .map(|_| vec![0_u8; plane_len])
            .collect::<Vec<_>>();
        let mut planes = buffers
            .iter_mut()
            .map(|samples| {
                PlaneMut::new(
                    samples,
                    info.width,
                    info.height,
                    stride_bytes,
                    info.sample_format,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut target = ImageViewMut::Planar {
            info,
            planes: &mut planes,
        };
        decode_into(input, &mut target, options).unwrap();
        buffers
    }

    fn interleaved_full_into(input: &[u8], info: &ImageInfo, options: &DecodeOptions) -> Vec<u8> {
        let bytes_per_sample = usize::from(info.sample_format.bits_per_sample.div_ceil(8));
        let stride_bytes =
            usize::try_from(info.width).unwrap() * usize::from(info.components) * bytes_per_sample;
        let mut samples = vec![0_u8; stride_bytes * usize::try_from(info.height).unwrap()];
        let mut target = ImageViewMut::Interleaved {
            info,
            samples: &mut samples,
            stride_bytes,
        };
        decode_into(input, &mut target, options).unwrap();
        samples
    }

    fn assert_full_component_into_rejects_atomically(
        input: &[u8],
        shape: &DecodeShape,
        options: &DecodeOptions,
    ) {
        let info = shape.image_info().unwrap();
        let bytes_per_sample = usize::from(info.sample_format.bits_per_sample.div_ceil(8));
        let plane_len = usize::try_from(info.width * info.height).unwrap() * bytes_per_sample;
        let stride_bytes = usize::try_from(info.width).unwrap() * bytes_per_sample;
        let mut buffers = (0..info.components)
            .map(|component| vec![0x60_u8 + u8::try_from(component).unwrap(); plane_len])
            .collect::<Vec<_>>();
        {
            let mut planes = buffers
                .iter_mut()
                .map(|samples| {
                    PlaneMut::new(
                        samples,
                        info.width,
                        info.height,
                        stride_bytes,
                        info.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(input, &mut target, options),
                Err(J2kError::InvalidInput { .. })
            ));
        }
        for (component, buffer) in buffers.iter().enumerate() {
            assert!(
                buffer
                    .iter()
                    .all(|sample| *sample == 0x60 + u8::try_from(component).unwrap())
            );
        }
    }

    fn assert_rendered_rejects_atomically(input: &[u8], bits_per_sample: u8) {
        let sample_format =
            SampleFormat::with_byte_order(bits_per_sample, false, Some(SampleEndian::Little))
                .unwrap();
        let info = ImageInfo::new(
            7,
            3,
            1,
            sample_format,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut samples = vec![0x6d; 42];
        {
            let plane = PlaneMut::new(&mut samples, 7, 3, 14, sample_format).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_into(input, &mut target, &DecodeOptions::default()).is_err());
        }
        assert!(samples.iter().all(|sample| *sample == 0x6d));
    }

    fn planar_partial_into(
        input: &[u8],
        info: &ImageInfo,
        options: &PartialDecodeOptions,
    ) -> Vec<Vec<u8>> {
        let plane_len = usize::try_from(info.width * info.height).unwrap();
        let mut buffers = (0..info.components)
            .map(|_| vec![0_u8; plane_len])
            .collect::<Vec<_>>();
        let mut planes = buffers
            .iter_mut()
            .map(|samples| {
                PlaneMut::new(
                    samples,
                    info.width,
                    info.height,
                    usize::try_from(info.width).unwrap(),
                    info.sample_format,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut target = ImageViewMut::Planar {
            info,
            planes: &mut planes,
        };
        decode_partial_into(input, &mut target, options).unwrap();
        buffers
    }

    fn execute_prepared(prepared: &PreparedPart1Decode<'_>) -> Vec<Vec<u8>> {
        let info = prepared.info();
        let plane_len = usize::try_from(info.width * info.height).unwrap();
        let mut buffers = (0..info.components)
            .map(|_| vec![0_u8; plane_len])
            .collect::<Vec<_>>();
        let mut planes = buffers
            .iter_mut()
            .map(|samples| {
                PlaneMut::new(
                    samples,
                    info.width,
                    info.height,
                    usize::try_from(info.width).unwrap(),
                    info.sample_format,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut target = ImageViewMut::Planar {
            info,
            planes: &mut planes,
        };
        execute_prepared_part1_decode_into_with_workspace(
            prepared,
            &mut target,
            &mut Part1DecodeWorkspace::new(),
            codestream::PreparedPart1ExecutionOptions::default(),
        )
        .unwrap();
        buffers
    }

    #[test]
    fn validates_uniform_and_varying_jp2_header_precision_against_siz() {
        let uniform = codestream(1);
        let uniform_jp2 = wrap_jp2(&uniform, 5, 3, 1, 7, None);
        let metadata = inspect(&uniform_jp2, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jp2);
        assert_eq!(metadata.image.unwrap().sample_format, SampleFormat::U8);

        let mut first_codestream_wins = uniform_jp2.clone();
        let different =
            codestream::encode_planar_u8_no_decomp_test_fixture(1, 1, &[&[0x2a_u8][..]]).unwrap();
        container::write_contiguous_codestream_box(&mut first_codestream_wins, &different).unwrap();
        assert_eq!(
            inspect(&first_codestream_wins, &InspectOptions::default())
                .unwrap()
                .image
                .unwrap()
                .width,
            5
        );

        let mut varying = codestream(3);
        let siz = marker_offset(&varying, [0xff, 0x51]);
        varying[siz + 43] = 0x89;
        let varying_jp2 = wrap_jp2(&varying, 5, 3, 3, 255, Some(&[7, 0x89, 7]));
        let metadata = inspect(&varying_jp2, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jp2);
        assert_eq!(metadata.codestream.unwrap().kind, CodestreamKind::J2k);
    }

    #[test]
    fn rejects_ihdr_geometry_and_component_mismatches_at_exact_fields() {
        let raw = codestream(1);
        for (width, height, components, field_offset, message_fragment) in [
            (5, 4, 1, 0_u64, "height"),
            (6, 3, 1, 4, "width"),
            (5, 3, 2, 8, "component count"),
        ] {
            let mut input = wrap_jp2(&raw, width, height, components, 7, None);
            if message_fragment == "component count" {
                set_first_colour(&mut input, 4, None);
            }
            let expected =
                (box_offset(&input, container::boxes::IMAGE_HEADER) + 8) as u64 + field_offset;
            assert!(matches!(
                inspect(&input, &InspectOptions::default()),
                Err(J2kError::InvalidInput { offset: Some(offset), message })
                    if offset == expected && message.contains(message_fragment)
            ));
        }
    }

    #[test]
    fn rejects_uniform_and_varying_siz_sample_mismatches_at_exact_fields() {
        let mut uniform = codestream(3);
        let siz = marker_offset(&uniform, [0xff, 0x51]);
        uniform[siz + 43] = 8;
        let uniform_jp2 = wrap_jp2(&uniform, 5, 3, 3, 7, None);
        let expected = (box_offset(&uniform_jp2, container::boxes::IMAGE_HEADER) + 18) as u64;
        assert!(matches!(
            inspect(&uniform_jp2, &InspectOptions::default()),
            Err(J2kError::InvalidInput { offset: Some(offset), .. }) if offset == expected
        ));

        let mut varying = codestream(3);
        let siz = marker_offset(&varying, [0xff, 0x51]);
        varying[siz + 43] = 0x89;
        let varying_jp2 = wrap_jp2(&varying, 5, 3, 3, 255, Some(&[7, 9, 7]));
        let expected = (box_offset(&varying_jp2, container::boxes::BITS_PER_COMPONENT) + 9) as u64;
        assert!(matches!(
            inspect(&varying_jp2, &InspectOptions::default()),
            Err(J2kError::InvalidInput { offset: Some(offset), message })
                if offset == expected && message.contains("entry 1")
        ));
    }

    #[test]
    fn invalid_jp2_metadata_does_not_mutate_caller_output() {
        let raw = codestream(1);
        let input = wrap_jp2(&raw, 6, 3, 1, 7, None);
        let info = ImageInfo::new(
            5,
            3,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut samples = vec![0x6d; 15];
        {
            let plane = PlaneMut::new(&mut samples, 5, 3, 5, SampleFormat::U8).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(&input, &mut target, &DecodeOptions::default()),
                Err(J2kError::InvalidInput { .. })
            ));
        }
        assert!(samples.iter().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn raw_j2k_is_unchanged_and_jph_rejects_a_part1_codestream() {
        let raw = codestream(1);
        assert_eq!(
            inspect(&raw, &InspectOptions::default()).unwrap().format,
            InputFormat::J2kCodestream
        );

        assert!(matches!(
            inspect(
                &wrap_jph(&raw, 5, 3, 1, 7, None),
                &InspectOptions::default()
            ),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("does not contain an HTJ2K codestream")
        ));
    }

    #[test]
    fn inspect_rejects_invalid_and_classifies_valid_optional_jp2_presentation() {
        let raw = codestream(1);
        let mut invalid_palette = wrap_jp2(&raw, 5, 3, 1, 7, None);
        append_jp2_header_child(
            &mut invalid_palette,
            presentation_box(container::boxes::PALETTE, &[0, 1, 1, 7, 0]),
        );
        assert!(matches!(
            inspect(&invalid_palette, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("palette and component-mapping")
        ));

        let mut redundant_definition = wrap_jp2(&raw, 5, 3, 1, 7, None);
        append_jp2_header_child(
            &mut redundant_definition,
            presentation_box(
                container::boxes::CHANNEL_DEFINITION,
                &[0, 1, 0, 0, 0, 0, 0, 1],
            ),
        );
        assert!(matches!(
            inspect(&redundant_definition, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. }) if message.contains("must omit")
        ));

        let rgb_raw = codestream(3);
        let mut incomplete_definition = wrap_jp2(&rgb_raw, 5, 3, 3, 7, None);
        append_jp2_header_child(
            &mut incomplete_definition,
            presentation_box(
                container::boxes::CHANNEL_DEFINITION,
                &[0, 1, 0, 0, 0, 1, 0, 0],
            ),
        );
        assert!(matches!(
            inspect(&incomplete_definition, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("must describe every")
        ));

        let mut palette = wrap_jp2(&raw, 5, 3, 1, 7, None);
        append_valid_optional_presentation(&mut palette, container::boxes::PALETTE);

        let mut reordered = wrap_jp2(&rgb_raw, 5, 3, 3, 7, None);
        append_jp2_header_child(
            &mut reordered,
            presentation_box(
                container::boxes::CHANNEL_DEFINITION,
                &[0, 3, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 1, 0, 2, 0, 0, 0, 3],
            ),
        );

        let mut icc = wrap_jp2(&raw, 5, 3, 1, 7, None);
        set_first_colour(&mut icc, 2, None);
        let mut reserved = wrap_jp2(&raw, 5, 3, 1, 7, None);
        set_first_colour(&mut reserved, 4, None);
        let mut sycc = wrap_jp2(&rgb_raw, 5, 3, 3, 7, None);
        set_first_colour(&mut sycc, 1, Some(18));

        // The general presentation renders enumerated sYCC.
        for input in [&palette, &reordered, &sycc] {
            assert_eq!(
                inspect(input, &InspectOptions::default()).unwrap().support,
                SupportStatus::Supported
            );
        }
        for (input, expected_feature, fragment) in [
            (&icc, UnsupportedFeature::ColorModel, "ICC"),
            (&reserved, UnsupportedFeature::ColorModel, "reserved"),
        ] {
            let metadata = inspect(input, &InspectOptions::default()).unwrap();
            assert!(matches!(
                metadata.support,
                SupportStatus::Unsupported {
                    feature,
                    ref detail,
                } if feature == expected_feature && detail.contains(fragment)
            ));
            let metadata = inspect(
                input,
                &InspectOptions {
                    classify_support: false,
                    ..InspectOptions::default()
                },
            )
            .unwrap();
            assert_eq!(
                metadata.support,
                SupportStatus::Unknown {
                    detail: "support classification was not requested".into()
                }
            );
        }

        let component_options = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        for invalid in [&redundant_definition, &incomplete_definition] {
            assert!(matches!(
                decode(invalid, &component_options),
                Err(J2kError::InvalidInput { .. })
            ));
        }
        decode(&reordered, &component_options).unwrap();
    }

    #[test]
    fn jph_unknown_colour_without_colr_is_valid_but_not_presented_as_supported() {
        let mut input = valid_jph(1);
        let image_header = box_offset(&input, container::boxes::IMAGE_HEADER);
        input[image_header + 20] = 1;
        let colour = box_offset(&input, container::boxes::COLOR_SPECIFICATION);
        input[colour + 4..colour + 8].copy_from_slice(b"free");

        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jph);
        assert!(matches!(
            metadata.support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                ref detail,
            } if detail.contains("unspecified")
        ));

        let mut known = input;
        known[image_header + 20] = 0;
        assert!(matches!(
            inspect(&known, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("omit colour specification")
        ));
    }

    #[test]
    fn first_jp2_colour_specification_controls_presentation_support() {
        let raw = codestream(1);
        let mut supported_then_reserved = wrap_jp2(&raw, 5, 3, 1, 7, None);
        append_jp2_header_child(
            &mut supported_then_reserved,
            colour_box(container::ColorSpecificationMethod::Vendor(4), None),
        );
        assert_eq!(
            inspect(&supported_then_reserved, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        );

        let mut reserved_then_supported = wrap_jp2(&raw, 5, 3, 1, 7, None);
        set_first_colour(&mut reserved_then_supported, 4, None);
        append_jp2_header_child(
            &mut reserved_then_supported,
            colour_box(container::ColorSpecificationMethod::Enumerated, Some(17)),
        );
        assert!(matches!(
            inspect(&reserved_then_supported, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                ref detail,
            } if detail.contains("reserved")
        ));
    }

    #[test]
    fn component_decode_ignores_jp2_presentation_metadata() {
        let raw = codestream(1);
        let reference = decode(
            &raw,
            &DecodeOptions {
                mode: DecodeMode::Components,
                target_layout: ComponentLayout::Planar,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        let mut inputs = Vec::new();

        let mut palette = wrap_jp2(&raw, 5, 3, 1, 7, None);
        append_valid_optional_presentation(&mut palette, container::boxes::PALETTE);
        inputs.push(palette);
        for method in [2, 4] {
            let mut input = wrap_jp2(&raw, 5, 3, 1, 7, None);
            set_first_colour(&mut input, method, None);
            inputs.push(input);
        }
        for input in inputs {
            let decoded = decode(
                &input,
                &DecodeOptions {
                    mode: DecodeMode::Components,
                    target_layout: ComponentLayout::Planar,
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!(decoded, reference);
            assert_eq!(
                decode_partial(&input, &PartialDecodeOptions::default()).unwrap(),
                reference
            );
        }
    }

    #[test]
    fn component_metadata_is_inferred_only_from_raw_output_components() {
        let raw = codestream(3);
        for (selection, expected_model) in [
            (ComponentSelection::All, ColorModel::Rgb),
            (ComponentSelection::Indices(vec![1]), ColorModel::Unknown),
        ] {
            let full_options = DecodeOptions {
                mode: DecodeMode::Components,
                requested_components: selection.clone(),
                target_layout: ComponentLayout::Planar,
                ..DecodeOptions::default()
            };
            let partial_options = PartialDecodeOptions {
                components: selection.clone(),
                ..PartialDecodeOptions::default()
            };
            let reference = decode(&raw, &full_options).unwrap();
            let reference_shape = decode_shape(&raw, &full_options).unwrap();
            let shape_info = reference_shape.image_info().unwrap();
            assert_eq!(reference.info.color_model, expected_model);
            assert_eq!(reference_shape.color_model, expected_model);
            assert_eq!(shape_info, reference.info);
            let reference_owned_into = planar_full_into(&raw, &reference.info, &full_options);
            let reference_shape_into = planar_full_into(&raw, &shape_info, &full_options);

            let reference_partial_info = decode_partial_info(&raw, &partial_options).unwrap();
            let reference_component_info =
                decode_partial_component_info(&raw, &partial_options).unwrap();
            let reference_prepared = prepare_part1_decode(&raw, &partial_options).unwrap();
            let reference_prepared_bytes = execute_prepared(&reference_prepared);
            let reference_partial_into =
                planar_partial_into(&raw, &reference_partial_info, &partial_options);
            assert_eq!(reference_partial_info.color_model, expected_model);
            assert_eq!(reference_prepared.info().color_model, expected_model);
            let reference_partial = decode_partial(&raw, &partial_options);
            assert_eq!(
                reference_partial.as_ref().unwrap().info.color_model,
                expected_model
            );

            for (index, input) in optional_presentation_inputs(&raw, 3)
                .into_iter()
                .enumerate()
            {
                let support = inspect(&input, &InspectOptions::default()).unwrap().support;
                // Index 3 is enumerated sYCC, which the general presentation
                // renders.
                if index <= 3 {
                    assert_eq!(support, SupportStatus::Supported);
                } else {
                    assert!(matches!(
                        support,
                        SupportStatus::Unsupported {
                            feature: UnsupportedFeature::ColorModel,
                            ..
                        }
                    ));
                }

                let decoded = decode(&input, &full_options).unwrap();
                let shape = decode_shape(&input, &full_options).unwrap();
                assert_eq!(decoded, reference);
                assert_eq!(shape, reference_shape);
                assert_eq!(shape.image_info().unwrap(), reference.info);
                assert_eq!(
                    planar_full_into(&input, &shape_info, &full_options),
                    reference_shape_into
                );
                assert_eq!(
                    planar_full_into(&input, &reference.info, &full_options),
                    reference_owned_into
                );

                assert_eq!(decode_partial(&input, &partial_options), reference_partial);
                assert_eq!(
                    decode_partial_info(&input, &partial_options).unwrap(),
                    reference_partial_info
                );
                assert_eq!(
                    decode_partial_component_info(&input, &partial_options).unwrap(),
                    reference_component_info
                );
                let prepared = prepare_part1_decode(&input, &partial_options).unwrap();
                assert_eq!(prepared.info(), reference_prepared.info());
                assert_eq!(
                    prepared.component_info(),
                    reference_prepared.component_info()
                );
                assert_eq!(execute_prepared(&prepared), reference_prepared_bytes);
                assert_eq!(
                    planar_partial_into(&input, &reference_partial_info, &partial_options),
                    reference_partial_into
                );
            }
        }

        let one_raw = codestream(1);
        let one_input = optional_presentation_inputs(&one_raw, 1)
            .into_iter()
            .next()
            .unwrap();
        let one_options = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        assert_eq!(
            decode(&one_input, &one_options).unwrap().info.color_model,
            ColorModel::Grayscale
        );
        assert_eq!(
            decode_shape(&one_input, &one_options).unwrap().color_model,
            ColorModel::Grayscale
        );
        let selected_one = DecodeOptions {
            requested_components: ComponentSelection::Indices(vec![0]),
            ..one_options
        };
        assert_eq!(
            decode(&one_input, &selected_one).unwrap().info.color_model,
            ColorModel::Unknown
        );
        assert_eq!(
            decode_shape(&one_input, &selected_one).unwrap().color_model,
            ColorModel::Unknown
        );
    }

    #[test]
    fn rendered_routes_reject_unsupported_jp2_presentation_before_mutation() {
        let mut raw = codestream(1);
        // RLCP remains outside the new mapped-presentation coding envelope.
        let cod = marker_offset(&raw, codestream::Marker::Cod.code().to_be_bytes());
        raw[cod + 5] = 1;
        let mut inputs = Vec::new();
        for box_type in [
            container::boxes::PALETTE,
            container::boxes::COMPONENT_MAPPING,
            container::boxes::CHANNEL_DEFINITION,
        ] {
            let mut input = wrap_jp2(&raw, 5, 3, 1, 7, None);
            append_valid_optional_presentation(&mut input, box_type);
            inputs.push((input, UnsupportedFeature::ContainerBox));
        }
        for (method, enumerated) in [(2, None), (4, None), (1, Some(99))] {
            let mut input = wrap_jp2(&raw, 5, 3, 1, 7, None);
            set_first_colour(&mut input, method, enumerated);
            inputs.push((input, UnsupportedFeature::ColorModel));
        }

        for (input, expected_feature) in inputs {
            // The general presentation describes the palette inputs from
            // their headers; decoding finds indices outside the table.
            assert_eq!(
                decode_shape(&input, &DecodeOptions::default()).is_ok(),
                expected_feature == UnsupportedFeature::ContainerBox
            );
            let result = decode(&input, &DecodeOptions::default());
            assert!(matches!(
                result,
                Err(J2kError::Unsupported { feature, .. }) if feature == expected_feature
            ));

            // A target that matches the described shape, so that the
            // refusal, not a target mismatch, leaves it unwritten.
            let interleaved =
                DecodeOptions::default().with_target_layout(ComponentLayout::Interleaved);
            let info = decode_shape(&input, &interleaved).map_or_else(
                |_| {
                    ImageInfo::new(
                        5,
                        3,
                        1,
                        SampleFormat::U8,
                        ColorModel::Grayscale,
                        ComponentLayout::Interleaved,
                    )
                    .unwrap()
                },
                |shape| shape.image_info().unwrap(),
            );
            let channels = usize::from(info.components);
            let mut samples = vec![0x6d; 15 * channels];
            {
                let mut target = ImageViewMut::Interleaved {
                    info: &info,
                    samples: &mut samples,
                    stride_bytes: 5 * channels,
                };
                assert!(matches!(
                    decode_into(&input, &mut target, &interleaved),
                    Err(J2kError::Unsupported { feature, .. }) if feature == expected_feature
                ));
            }
            assert!(samples.iter().all(|sample| *sample == 0x6d));
        }
    }

    #[test]
    fn direct_enumerated_srgb_and_greyscale_preserve_admitted_decode() {
        for components in [1, 3] {
            let raw = codestream(components);
            let jp2 = wrap_jp2(&raw, 5, 3, u16::try_from(components).unwrap(), 7, None);
            assert_eq!(
                inspect(&jp2, &InspectOptions::default()).unwrap().support,
                SupportStatus::Supported
            );
            for options in [
                DecodeOptions::default(),
                DecodeOptions {
                    mode: DecodeMode::Components,
                    target_layout: ComponentLayout::Planar,
                    ..DecodeOptions::default()
                },
            ] {
                assert_eq!(
                    decode(&jp2, &options),
                    decode(&raw, &options),
                    "JP2 direct colour metadata must not change the admitted raw-codestream result"
                );
            }
            assert_eq!(
                decode_partial(&jp2, &PartialDecodeOptions::default()),
                decode_partial(&raw, &PartialDecodeOptions::default()),
                "direct JP2 colour metadata must not change native partial component decode"
            );
        }
    }

    #[test]
    fn direct_high_precision_greyscale_preserves_exact_native_code_values() {
        for bits_per_sample in [9, 12, 16] {
            let (raw, expected_bytes, expected_values) =
                high_precision_greyscale_codestream(bits_per_sample);
            let jp2 = wrap_jp2(&raw, 7, 3, 1, bits_per_sample - 1, None);
            let sample_format =
                SampleFormat::with_byte_order(bits_per_sample, false, Some(SampleEndian::Little))
                    .unwrap();
            assert_eq!(
                inspect(&jp2, &InspectOptions::default()).unwrap().support,
                SupportStatus::Supported
            );

            let component_options = DecodeOptions {
                mode: DecodeMode::Components,
                target_layout: ComponentLayout::Planar,
                ..DecodeOptions::default()
            };
            let raw_component = decode(&raw, &component_options).unwrap();
            let jp2_component = decode(&jp2, &component_options).unwrap();
            assert_eq!(jp2_component, raw_component);
            assert_eq!(planar_bytes(&jp2_component), &[expected_bytes.as_slice()]);
            assert_eq!(jp2_component.component_info[0].source_component, Some(0));

            let planar_options = DecodeOptions {
                target_layout: ComponentLayout::Planar,
                ..DecodeOptions::default()
            };
            let planar_shape = decode_shape(&jp2, &planar_options).unwrap();
            assert_eq!(
                (
                    planar_shape.width,
                    planar_shape.height,
                    planar_shape.codestream_components,
                    planar_shape.colour_channels,
                    planar_shape.output_components,
                ),
                (7, 3, 1, 1, 1)
            );
            assert_eq!(planar_shape.sample_format, sample_format);
            assert_eq!(planar_shape.byte_order, Some(SampleEndian::Little));
            assert_eq!(planar_shape.color_model, ColorModel::Grayscale);
            assert_eq!(planar_shape.mode, DecodeMode::Rendered);

            let first_rendered = decode(&jp2, &planar_options).unwrap();
            let second_rendered = decode(&jp2, &planar_options).unwrap();
            assert_eq!(first_rendered, second_rendered);
            assert_eq!(first_rendered.info, planar_shape.image_info().unwrap());
            assert_eq!(planar_bytes(&first_rendered), &[expected_bytes.as_slice()]);
            assert!(
                first_rendered
                    .component_info
                    .iter()
                    .all(|component| component.source_component.is_none())
            );
            let logical = planar_bytes(&first_rendered)[0]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| u16::from_le_bytes([sample[0], sample[1]]))
                .collect::<Vec<_>>();
            assert_eq!(logical, expected_values);
            assert!(
                logical
                    .iter()
                    .all(|value| { bits_per_sample == 16 || (*value >> bits_per_sample) == 0 })
            );
            assert_eq!(
                planar_full_into(&jp2, &first_rendered.info, &planar_options),
                vec![expected_bytes.clone()]
            );

            let interleaved_options = DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..DecodeOptions::default()
            };
            let interleaved_shape = decode_shape(&jp2, &interleaved_options).unwrap();
            assert_eq!(interleaved_shape.layout, ComponentLayout::Interleaved);
            assert_eq!(
                interleaved_shape.image_info().unwrap(),
                ImageInfo {
                    layout: ComponentLayout::Interleaved,
                    ..first_rendered.info.clone()
                }
            );
            let interleaved = decode(&jp2, &interleaved_options).unwrap();
            let ImageData::Interleaved(interleaved_bytes) = interleaved.data else {
                panic!("one-channel rendered output must be interleaved")
            };
            assert_eq!(interleaved_bytes, expected_bytes);
            assert_eq!(
                interleaved_full_into(
                    &jp2,
                    &interleaved_shape.image_info().unwrap(),
                    &interleaved_options,
                ),
                interleaved_bytes
            );
            // The raw codestream carries no colour specification; the
            // general presentation renders its one component as greyscale.
            assert_general_presentation_renders(&raw);
        }
    }

    #[test]
    fn direct_high_precision_greyscale_rejects_nearby_profiles_before_mutation() {
        let (raw, _, _) = high_precision_greyscale_codestream(12);
        let siz = marker_offset(&raw, codestream::Marker::Siz.code().to_be_bytes());
        let cod = marker_offset(&raw, codestream::Marker::Cod.code().to_be_bytes());

        let precision_mismatch = wrap_jp2(&raw, 7, 3, 1, 12, None);
        let sign_mismatch = wrap_jp2(&raw, 7, 3, 1, 0x80 | 11, None);
        let missing_bpcc = wrap_jp2(&raw, 7, 3, 1, 255, None);
        let contradictory_bpcc = wrap_jp2(&raw, 7, 3, 1, 255, Some(&[12]));

        let mut signed_raw = raw.clone();
        signed_raw[siz + 40] |= 0x80;
        let signed = wrap_jp2(&signed_raw, 7, 3, 1, 0x80 | 11, None);

        let mut precision_17_raw = raw.clone();
        precision_17_raw[siz + 40] = 16;
        let precision_17 = wrap_jp2(&precision_17_raw, 7, 3, 1, 16, None);

        let mut non_unit_raw = raw.clone();
        non_unit_raw[siz + 41] = 2;
        let non_unit = wrap_jp2(&non_unit_raw, 7, 3, 1, 11, None);

        let mut registered_raw = raw.clone();
        let sot = marker_offset(
            &registered_raw,
            codestream::Marker::Sot.code().to_be_bytes(),
        );
        registered_raw.splice(sot..sot, [0xff, 0x63, 0, 6, 0, 0, 0, 1]);
        let registered = wrap_jp2(&registered_raw, 7, 3, 1, 11, None);

        let mut zero_registered_raw = raw.clone();
        let sot = marker_offset(
            &zero_registered_raw,
            codestream::Marker::Sot.code().to_be_bytes(),
        );
        zero_registered_raw.splice(sot..sot, [0xff, 0x63, 0, 6, 0, 0, 0, 0]);
        let zero_registered = wrap_jp2(&zero_registered_raw, 7, 3, 1, 11, None);

        let mut mct_raw = raw.clone();
        mct_raw[cod + 8] = 1;
        let mct = wrap_jp2(&mct_raw, 7, 3, 1, 11, None);

        let mut nonzero_origin_raw = raw.clone();
        nonzero_origin_raw[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        let nonzero_origin = wrap_jp2(&nonzero_origin_raw, 6, 3, 1, 11, None);

        let mut multiple_tiles_raw = raw.clone();
        multiple_tiles_raw[siz + 22..siz + 26].copy_from_slice(&4_u32.to_be_bytes());
        let multiple_tiles = wrap_jp2(&multiple_tiles_raw, 7, 3, 1, 11, None);

        let (_, sixteen_bytes, _) = high_precision_greyscale_codestream(16);
        let one_decomposition =
            codestream::encode_grayscale_u16_le_one_decomp(codestream::GrayscaleU16LeEncode {
                width: 7,
                height: 3,
                samples: &sixteen_bytes,
                stride_bytes: 14,
            })
            .unwrap();
        let one_decomposition = wrap_jp2(&one_decomposition, 7, 3, 1, 15, None);

        let rgb_samples = vec![0_u8; 7 * 3 * 3 * 2];
        let rgb_raw = codestream::encode_rgb_u16_le_no_decomp(codestream::RgbU16LeEncode {
            width: 7,
            height: 3,
            samples: &rgb_samples,
            stride_bytes: 42,
        })
        .unwrap();
        let mut wrong_channels = wrap_jp2(&rgb_raw, 7, 3, 3, 15, None);
        set_first_colour(&mut wrong_channels, 1, Some(17));

        let mut mixed_raw = rgb_raw.clone();
        let mixed_siz = marker_offset(&mixed_raw, codestream::Marker::Siz.code().to_be_bytes());
        mixed_raw[mixed_siz + 43] = 11;
        let mixed_precision = wrap_jp2(&mixed_raw, 7, 3, 3, 255, Some(&[15, 11, 15]));

        // The general presentation describes the one-entry palettes from
        // their headers, then finds the 12-bit indices outside the table.
        for box_type in [
            container::boxes::PALETTE,
            container::boxes::COMPONENT_MAPPING,
            container::boxes::CHANNEL_DEFINITION,
        ] {
            let mut input = wrap_jp2(&raw, 7, 3, 1, 11, None);
            append_valid_optional_presentation(&mut input, box_type);
            assert!(decode_shape(&input, &DecodeOptions::default()).is_ok());
            assert!(matches!(
                decode(&input, &DecodeOptions::default()),
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ContainerBox,
                    ..
                })
            ));
            assert_rendered_rejects_atomically(&input, 12);
        }
        let mut indirect_inputs = Vec::new();
        for (method, enumerated) in [(2, None), (4, None), (1, Some(16)), (1, Some(99))] {
            let mut input = wrap_jp2(&raw, 7, 3, 1, 11, None);
            set_first_colour(&mut input, method, enumerated);
            indirect_inputs.push(input);
        }
        let mut extra_colour = wrap_jp2(&raw, 7, 3, 1, 11, None);
        append_jp2_header_child(
            &mut extra_colour,
            colour_box(container::ColorSpecificationMethod::Enumerated, Some(17)),
        );

        let mut multiple_codestreams = wrap_jp2(&raw, 7, 3, 1, 11, None);
        container::write_contiguous_codestream_box(&mut multiple_codestreams, &raw).unwrap();

        let mut jph = Vec::new();
        container::write_signature_box(&mut jph).unwrap();
        container::write_file_type_box(&mut jph, container::ContainerKind::Jph, 0, &[]).unwrap();
        container::write_contiguous_codestream_box(&mut jph, &raw).unwrap();

        let mut rejected = vec![
            precision_mismatch,
            sign_mismatch,
            missing_bpcc,
            contradictory_bpcc,
            non_unit,
            registered,
            mct,
            multiple_tiles,
            wrong_channels,
            mixed_precision,
            multiple_codestreams,
            jph,
        ];
        rejected.extend(indirect_inputs);
        // Enumerated greyscale carries unsigned values only (I.5.3.3), so
        // the general presentation refuses the signed neighbour too.
        assert!(matches!(
            decode(&signed, &DecodeOptions::default()),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ColorModel,
                ..
            })
        ));
        rejected.push(signed);
        // Neighbours whose codestream the general Part 1 path admits render
        // their one component as greyscale through the general presentation,
        // at its own precision, under the first colour specification.
        for input in [
            precision_17,
            zero_registered,
            nonzero_origin,
            one_decomposition,
            raw.clone(),
            extra_colour,
        ] {
            assert_general_presentation_renders(&input);
        }
        for input in rejected {
            assert!(decode_shape(&input, &DecodeOptions::default()).is_err());
            assert!(decode(&input, &DecodeOptions::default()).is_err());
            assert_rendered_rejects_atomically(&input, 12);
        }
    }

    #[test]
    fn bounded_sycc_projection_is_exact_for_ramps_edges_conversion_and_clipping() {
        assert_eq!(
            [-1.0, -0.5, -0.49, 0.0, 0.49, 0.5, 1.5, 254.49, 254.5, 300.0,].map(round_and_clip_u8),
            [0, 0, 0, 0, 0, 1, 2, 254, 255, 255]
        );
        let luma = vec![
            0, 32, 64, 96, 128, 160, 192, 224, 255, 1, 127, 200, 250, 80, 40,
        ];
        let decoded = codestream::DecodedImage {
            width: 5,
            height: 3,
            bits_per_sample: 8,
            signed: false,
            components: [
                luma,
                vec![128, 0, 255, 64, 192, 128],
                vec![128, 255, 0, 192, 64, 128],
            ]
            .into_iter()
            .map(|samples| codestream::DecodedComponent { samples })
            .collect(),
        };
        let rendered = render_bounded_sycc_420(decoded).unwrap();
        assert_eq!((rendered.width, rendered.height), (5, 3));
        assert_eq!(
            rendered
                .components
                .iter()
                .map(|component| component.samples.as_slice())
                .collect::<Vec<_>>(),
            vec![
                &[
                    0, 32, 242, 255, 0, 160, 192, 255, 255, 0, 217, 255, 160, 0, 40
                ][..],
                &[
                    0, 32, 17, 49, 176, 160, 192, 177, 208, 49, 103, 176, 255, 104, 40
                ][..],
                &[0, 32, 0, 0, 255, 160, 192, 0, 28, 226, 14, 87, 255, 193, 40][..],
            ]
        );
    }

    #[test]
    fn bounded_sycc_jp2_preserves_native_planes_and_renders_all_full_decode_routes() {
        let luma = [
            0, 32, 64, 96, 128, 160, 192, 224, 255, 1, 127, 200, 250, 80, 40,
        ];
        let cb = [128, 0, 255, 64, 192, 128];
        let cr = [128, 255, 0, 192, 64, 128];
        let raw = sycc_codestream(5, 3, &luma, &cb, &cr);
        let jp2 = wrap_sycc_jp2(&raw, 5, 3);
        assert_eq!(
            inspect(&jp2, &InspectOptions::default()).unwrap().support,
            SupportStatus::Supported
        );

        let native_options = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let raw_native_shape = decode_shape(&raw, &native_options).unwrap();
        let jp2_native_shape = decode_shape(&jp2, &native_options).unwrap();
        assert_eq!(raw_native_shape, jp2_native_shape);
        assert_eq!(jp2_native_shape.mode, DecodeMode::Components);
        assert_eq!(
            (
                jp2_native_shape.width,
                jp2_native_shape.height,
                jp2_native_shape.output_components,
            ),
            (5, 3, 3)
        );
        let native = decode(&jp2, &native_options).unwrap();
        assert_eq!(decode(&raw, &native_options).unwrap(), native);
        assert_eq!(native.info, jp2_native_shape.image_info().unwrap());
        assert_eq!(
            native
                .component_info
                .iter()
                .map(|component| (component.width, component.height))
                .collect::<Vec<_>>(),
            [(5, 3), (3, 2), (3, 2)]
        );
        assert_eq!(
            planar_bytes(&native),
            &[luma.as_slice(), cb.as_slice(), cr.as_slice()]
        );
        assert_eq!(
            planar_bytes(&native)
                .iter()
                .map(|plane| plane.len())
                .collect::<Vec<_>>(),
            [15, 6, 6]
        );
        assert_eq!(
            decode_partial(&jp2, &PartialDecodeOptions::default()).unwrap(),
            native
        );
        assert_full_component_into_rejects_atomically(&raw, &raw_native_shape, &native_options);
        assert_full_component_into_rejects_atomically(&jp2, &jp2_native_shape, &native_options);

        let expected = [
            vec![
                0, 32, 242, 255, 0, 160, 192, 255, 255, 0, 217, 255, 160, 0, 40,
            ],
            vec![
                0, 32, 17, 49, 176, 160, 192, 177, 208, 49, 103, 176, 255, 104, 40,
            ],
            vec![0, 32, 0, 0, 255, 160, 192, 0, 28, 226, 14, 87, 255, 193, 40],
        ];
        let planar_options = DecodeOptions {
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let shape = decode_shape(&jp2, &planar_options).unwrap();
        assert_eq!(
            (shape.width, shape.height, shape.output_components),
            (5, 3, 3)
        );
        assert_eq!(shape.sample_format, SampleFormat::U8);
        assert_eq!(shape.color_model, ColorModel::Rgb);
        let rendered = decode(&jp2, &planar_options).unwrap();
        assert_eq!(rendered.info, shape.image_info().unwrap());
        assert_eq!(planar_bytes(&rendered), expected.as_slice());
        assert!(
            rendered
                .component_info
                .iter()
                .all(|component| component.source_component.is_none())
        );
        assert_eq!(
            planar_full_into(&jp2, &rendered.info, &planar_options),
            expected
        );

        let interleaved_options = DecodeOptions {
            target_layout: ComponentLayout::Interleaved,
            ..DecodeOptions::default()
        };
        let interleaved = decode(&jp2, &interleaved_options).unwrap();
        let ImageData::Interleaved(samples) = interleaved.data else {
            panic!("rendered output must be interleaved")
        };
        let expected_interleaved = (0..15)
            .flat_map(|sample| expected.iter().map(move |plane| plane[sample]))
            .collect::<Vec<_>>();
        assert_eq!(samples, expected_interleaved);
    }

    #[test]
    fn bounded_sycc_jp2_accepts_zero_registration_and_rejects_nearby_profiles() {
        let luma = [128_u8; 15];
        let cb = [128_u8; 6];
        let cr = [128_u8; 6];
        let raw = sycc_codestream(5, 3, &luma, &cb, &cr);

        let mut zero_crg = raw.clone();
        insert_crg(&mut zero_crg, [0; 6]);
        let zero_crg = wrap_sycc_jp2(&zero_crg, 5, 3);
        assert!(decode(&zero_crg, &DecodeOptions::default()).is_ok());

        let mut nonzero_crg = raw.clone();
        insert_crg(&mut nonzero_crg, [0, 0, 0, 1, 0, 0]);
        let nonzero_crg = wrap_sycc_jp2(&nonzero_crg, 5, 3);

        let component_options = DecodeOptions {
            mode: DecodeMode::Components,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        for input in [&zero_crg, &nonzero_crg] {
            assert_eq!(
                planar_bytes(&decode(input, &component_options).unwrap()),
                &[luma.as_slice(), cb.as_slice(), cr.as_slice()]
            );
        }

        let wrong_sampling = codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            5,
            3,
            &[
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: &luma,
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 1,
                    samples: &[128; 9],
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: &cr,
                },
            ],
        )
        .unwrap();
        let wrong_sampling = wrap_sycc_jp2(&wrong_sampling, 5, 3);

        let mut extra_colour = wrap_sycc_jp2(&raw, 5, 3);
        append_jp2_header_child(
            &mut extra_colour,
            colour_box(container::ColorSpecificationMethod::Enumerated, Some(16)),
        );

        let mut multiple_codestreams = wrap_sycc_jp2(&raw, 5, 3);
        container::write_contiguous_codestream_box(&mut multiple_codestreams, &raw).unwrap();

        let mut channel_definition = wrap_sycc_jp2(&raw, 5, 3);
        append_valid_optional_presentation(
            &mut channel_definition,
            container::boxes::CHANNEL_DEFINITION,
        );

        for input in [
            nonzero_crg,
            wrong_sampling,
            extra_colour,
            multiple_codestreams,
            channel_definition,
        ] {
            assert!(matches!(
                decode(&input, &DecodeOptions::default()),
                Err(J2kError::Unsupported { .. })
            ));
        }

        for (marker, data) in [
            (codestream::Marker::Poc, &[0, 0, 0, 1, 1, 3, 0][..]),
            (codestream::Marker::Rgn, &[0, 0, 1][..]),
            (codestream::Marker::Qcc, &[0, 0, 5 << 3][..]),
            (codestream::Marker::Unknown(0xff79), &[0][..]),
        ] {
            let support = [false, true].map(|unsupported_before_crg| {
                let codestream =
                    sycc_marker_permutation(&raw, marker, data, unsupported_before_crg);
                let permutation = wrap_sycc_jp2(&codestream, 5, 3);
                let support = inspect(&permutation, &InspectOptions::default())
                    .unwrap()
                    .support;
                assert!(matches!(support, SupportStatus::Unsupported { .. }));
                // Component mode decodes the file's codestream as the raw
                // codestream decodes, on the general Part 1 path where it
                // admits the codestream.
                match decode(&codestream, &component_options) {
                    Ok(expected) => {
                        let (image, route) =
                            decode_with_route(&permutation, &component_options).unwrap();
                        assert_eq!(route, DecodeRoute::GeneralPart1);
                        assert_eq!(image, expected);
                    }
                    Err(J2kError::Unsupported { .. }) => assert!(matches!(
                        decode(&permutation, &component_options),
                        Err(J2kError::Unsupported { .. })
                    )),
                    Err(error) => panic!("{error:?}"),
                }
                assert!(matches!(
                    decode(&permutation, &DecodeOptions::default()),
                    Err(J2kError::Unsupported { .. })
                ));
                support
            });
            assert_eq!(support[0], support[1]);
            assert!(matches!(
                &support[0],
                SupportStatus::Unsupported { detail, .. } if !detail.contains("CRG")
            ));
        }
        assert!(matches!(
            decode(&raw, &DecodeOptions::default()),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));
    }

    #[test]
    fn rendered_partial_sycc_matches_oracle_crops_stitching_and_all_output_routes() {
        let (jp2, oracle) = rendered_partial_fixture();
        let full_options = PartialDecodeOptions::default();
        let full = decode_rendered_partial(&jp2, &full_options).unwrap();
        assert_eq!(planar_bytes(&full), oracle.as_slice());
        assert_eq!(decode(&jp2, &DecodeOptions::default()).unwrap(), full);
        assert_eq!(
            full.component_info
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![(None, 0, 0, 129, 65, 1, 1); 3]
        );

        let interleaved_options = PartialDecodeOptions {
            target_layout: ComponentLayout::Interleaved,
            ..PartialDecodeOptions::default()
        };
        let interleaved = decode_rendered_partial(&jp2, &interleaved_options).unwrap();
        let ImageData::Interleaved(interleaved_bytes) = interleaved.data else {
            panic!("rendered partial interleaved output was not interleaved")
        };
        let expected_interleaved = (0..129_usize * 65)
            .flat_map(|sample| oracle.iter().map(move |plane| plane[sample]))
            .collect::<Vec<_>>();
        assert_eq!(interleaved_bytes, expected_interleaved);
        let interleaved_info = decode_rendered_partial_info(&jp2, &interleaved_options).unwrap();
        let mut caller_interleaved = vec![0xa5; 129 * 65 * 3];
        {
            let mut target = ImageViewMut::Interleaved {
                info: &interleaved_info,
                samples: &mut caller_interleaved,
                stride_bytes: 129 * 3,
            };
            decode_rendered_partial_into(&jp2, &mut target, &interleaved_options).unwrap();
        }
        assert_eq!(caller_interleaved, expected_interleaved);

        let mut stitched = (0..3).map(|_| vec![0_u8; 129 * 65]).collect::<Vec<_>>();
        let mut stitched_interleaved = vec![0_u8; 129 * 65 * 3];
        for ys in [0_u32, 17, 32]
            .windows(2)
            .chain(core::iter::once(&[32, 65][..]))
        {
            for xs in [0_u32, 31, 64]
                .windows(2)
                .chain(core::iter::once(&[64, 129][..]))
            {
                let region = Region {
                    x: xs[0],
                    y: ys[0],
                    width: xs[1] - xs[0],
                    height: ys[1] - ys[0],
                };
                let options = PartialDecodeOptions {
                    region: Some(region),
                    ..PartialDecodeOptions::default()
                };
                let partial = decode_rendered_partial(&jp2, &options).unwrap();
                let expected = crop_rgb(&oracle, 129, region);
                assert_eq!(planar_bytes(&partial), expected.as_slice());
                assert_eq!(
                    partial.info,
                    decode_rendered_partial_info(&jp2, &options).unwrap()
                );
                assert!(partial.component_info.iter().all(|component| {
                    component.source_component.is_none()
                        && component.x_origin == region.x
                        && component.y_origin == region.y
                        && component.width == region.width
                        && component.height == region.height
                        && component.horizontal_separation == 1
                        && component.vertical_separation == 1
                }));
                let (_, into) = rendered_partial_into_buffers(&jp2, &options);
                assert_eq!(into, expected);
                for row in 0..region.height {
                    for column in 0..region.width {
                        let source = usize::try_from(row * region.width + column).unwrap();
                        let destination =
                            usize::try_from((region.y + row) * 129 + region.x + column).unwrap();
                        for component in 0..3 {
                            stitched[component][destination] = expected[component][source];
                            stitched_interleaved[destination * 3 + component] =
                                expected[component][source];
                        }
                    }
                }
            }
        }
        assert_eq!(stitched, oracle);
        assert_eq!(stitched_interleaved, expected_interleaved);

        for region in [
            Region {
                x: 65,
                y: 33,
                width: 17,
                height: 9,
            },
            Region {
                x: 127,
                y: 63,
                width: 2,
                height: 2,
            },
            Region {
                x: 0,
                y: 0,
                width: 129,
                height: 65,
            },
        ] {
            let options = PartialDecodeOptions {
                region: Some(region),
                ..PartialDecodeOptions::default()
            };
            assert_eq!(
                planar_bytes(&decode_rendered_partial(&jp2, &options).unwrap()),
                crop_rgb(&oracle, 129, region).as_slice()
            );
        }

        let narrow_options = PartialDecodeOptions {
            region: Some(Region {
                x: 65,
                y: 33,
                width: 17,
                height: 9,
            }),
            ..PartialDecodeOptions::default()
        };
        let narrow_plan = prepare_bounded_jp2_sycc_partial(
            &jp2,
            &narrow_options,
            BoundedSyccMetadataPolicy::DirectPartial,
        )
        .unwrap();
        assert_eq!(
            narrow_plan.route,
            BoundedSyccPartialRoute::PreparedSelective
        );
        assert_eq!(
            narrow_plan.prepared.region(),
            codestream::TileRegionRequest {
                x: 64,
                y: 32,
                width: 18,
                height: 10,
            }
        );
        let (_, narrow_work) =
            execute_bounded_sycc_partial(&narrow_plan, ComponentLayout::Planar).unwrap();
        let full_plan = prepare_bounded_jp2_sycc_partial(
            &jp2,
            &full_options,
            BoundedSyccMetadataPolicy::DirectPartial,
        )
        .unwrap();
        let (_, full_work) =
            execute_bounded_sycc_partial(&full_plan, ComponentLayout::Planar).unwrap();
        assert!(narrow_work.packet_body_bytes_skipped > 0);
        assert!(narrow_work.executed_code_blocks < full_work.executed_code_blocks);
        assert!(narrow_work.output_samples < full_work.output_samples);
        assert_eq!(narrow_work.full_output_allocation_bytes, 0);
    }

    #[test]
    fn reversible_full_sycc_preserves_inert_metadata_while_partial_remains_strict() {
        let (jp2, _) = rendered_partial_fixture();
        let full = decode(&jp2, &DecodeOptions::default()).unwrap();
        let partial_options = PartialDecodeOptions {
            region: Some(Region {
                x: 65,
                y: 33,
                width: 17,
                height: 9,
            }),
            ..PartialDecodeOptions::default()
        };
        for box_type in [
            container::boxes::XML,
            container::boxes::UUID,
            container::FourCc::new(*b"vend"),
        ] {
            let mut with_metadata = jp2.clone();
            container::write_box(&mut with_metadata, box_type, &[1, 2, 3, 4]).unwrap();
            assert_eq!(
                decode(&with_metadata, &DecodeOptions::default()).unwrap(),
                full
            );
            assert!(decode_rendered_partial(&with_metadata, &partial_options).is_err());
            assert!(decode_rendered_partial_info(&with_metadata, &partial_options).is_err());
        }
    }

    #[test]
    fn rendered_partial_sycc_fail_closed_matrix_and_atomicity() {
        let (jp2, _) = rendered_partial_fixture();
        let admitted = PartialDecodeOptions {
            region: Some(Region {
                x: 65,
                y: 33,
                width: 17,
                height: 9,
            }),
            ..PartialDecodeOptions::default()
        };
        let mut raw = container::parse(&jp2)
            .unwrap()
            .primary_codestream(&jp2)
            .unwrap()
            .unwrap()
            .to_vec();
        let mut zero_crg = raw.clone();
        insert_crg(&mut zero_crg, [0; 6]);
        let zero_crg = wrap_sycc_jp2(&zero_crg, 129, 65);
        assert_eq!(
            decode_rendered_partial(&zero_crg, &admitted).unwrap(),
            decode_rendered_partial(&jp2, &admitted).unwrap()
        );

        let parsed = codestream::parse(&raw).unwrap();
        let tile = parsed.tiles.first().unwrap();
        let payload_start = tile.payload_offset.unwrap();
        let payload_end = payload_start + tile.payload_len.unwrap();
        let full_options = PartialDecodeOptions::default();
        let selected_entropy_failure =
            (payload_start..payload_end.saturating_sub(1)).find_map(|offset| {
                let mut malformed = raw.clone();
                malformed[offset] = 0xff;
                malformed[offset + 1] = 0x90;
                let malformed = wrap_sycc_jp2(&malformed, 129, 65);
                (decode_rendered_partial_info(&malformed, &full_options).is_ok()
                    && decode_rendered_partial(&malformed, &full_options).is_err())
                .then_some(malformed)
            });
        let selected_entropy_failure =
            selected_entropy_failure.expect("selected entropy mutation must fail execution");
        let full_info = decode_rendered_partial_info(&jp2, &full_options).unwrap();
        let mut entropy_sentinels = (0..3)
            .map(|component| vec![0x71 + component; 129 * 65])
            .collect::<Vec<_>>();
        {
            let mut planes = entropy_sentinels
                .iter_mut()
                .map(|samples| PlaneMut::new(samples, 129, 65, 129, SampleFormat::U8).unwrap())
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &full_info,
                planes: &mut planes,
            };
            assert!(
                decode_rendered_partial_into(
                    &selected_entropy_failure,
                    &mut target,
                    &full_options,
                )
                .is_err()
            );
        }
        for (component, samples) in entropy_sentinels.iter().enumerate() {
            assert!(
                samples
                    .iter()
                    .all(|sample| *sample == 0x71 + component as u8)
            );
        }

        for options in [
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 1,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: u32::MAX,
                    y: 0,
                    width: 2,
                    height: 1,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 128,
                    y: 64,
                    width: 2,
                    height: 1,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                region: None,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 0 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![0, 1, 2]),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..admitted.clone()
            },
        ] {
            assert!(decode_rendered_partial(&jp2, &options).is_err());
            assert!(decode_rendered_partial_info(&jp2, &options).is_err());
        }
        assert!(decode_rendered_partial(&[], &admitted).is_err());
        assert!(decode_rendered_partial(&raw, &admitted).is_err());

        let cod = marker_offset(&raw, codestream::Marker::Cod.code().to_be_bytes());
        raw[cod + 13] = 0;
        let irreversible = wrap_sycc_jp2(&raw, 129, 65);
        assert!(decode_rendered_partial(&irreversible, &admitted).is_err());

        let mut negative_inputs = Vec::new();
        let original_raw = container::parse(&jp2)
            .unwrap()
            .primary_codestream(&jp2)
            .unwrap()
            .unwrap()
            .to_vec();
        let mut nonzero_crg = original_raw.clone();
        insert_crg(&mut nonzero_crg, [0, 0, 0, 1, 0, 0]);
        negative_inputs.push(wrap_sycc_jp2(&nonzero_crg, 129, 65));
        let mut duplicate_crg = original_raw.clone();
        insert_crg(&mut duplicate_crg, [0; 6]);
        insert_crg(&mut duplicate_crg, [0; 6]);
        negative_inputs.push(wrap_sycc_jp2(&duplicate_crg, 129, 65));
        let mut mct = original_raw.clone();
        let cod = marker_offset(&mct, codestream::Marker::Cod.code().to_be_bytes());
        mct[cod + 8] = 1;
        negative_inputs.push(wrap_sycc_jp2(&mct, 129, 65));
        for box_type in [
            container::boxes::PALETTE,
            container::boxes::COMPONENT_MAPPING,
            container::boxes::CHANNEL_DEFINITION,
            container::boxes::XML,
            container::boxes::UUID,
            container::FourCc::new(*b"vend"),
        ] {
            let mut candidate = jp2.clone();
            append_jp2_header_child(&mut candidate, presentation_box(box_type, &[0, 0, 0, 0]));
            negative_inputs.push(candidate);
        }
        let mut extra_colour = jp2.clone();
        append_jp2_header_child(
            &mut extra_colour,
            colour_box(container::ColorSpecificationMethod::Enumerated, Some(16)),
        );
        negative_inputs.push(extra_colour);
        let mut multiple_codestreams = jp2.clone();
        container::write_contiguous_codestream_box(&mut multiple_codestreams, &original_raw)
            .unwrap();
        negative_inputs.push(multiple_codestreams);
        for (label, offset, value) in [
            ("signed", 40_usize, 0x87_u8),
            ("nine bit", 40, 8),
            ("wrong sampling", 44, 1),
        ] {
            let mut mutated = original_raw.clone();
            let siz = marker_offset(&mutated, codestream::Marker::Siz.code().to_be_bytes());
            if label == "signed" || label == "nine bit" {
                for component in 0..3 {
                    mutated[siz + offset + component * 3] = value;
                }
                let mut candidate = wrap_sycc_jp2(&mutated, 129, 65);
                let ihdr = box_offset(&candidate, container::boxes::IMAGE_HEADER);
                candidate[ihdr + 18] = value;
                negative_inputs.push(candidate);
            } else {
                mutated[siz + offset] = value;
                negative_inputs.push(wrap_sycc_jp2(&mutated, 129, 65));
            }
        }
        for offset in [14_usize, 18, 30, 34] {
            let mut mutated = original_raw.clone();
            let siz = marker_offset(&mutated, codestream::Marker::Siz.code().to_be_bytes());
            mutated[siz + offset..siz + offset + 4].copy_from_slice(&1_u32.to_be_bytes());
            negative_inputs.push(wrap_sycc_jp2(&mutated, 129, 65));
        }
        let mut multiple_tiles = original_raw.clone();
        let siz = marker_offset(
            &multiple_tiles,
            codestream::Marker::Siz.code().to_be_bytes(),
        );
        multiple_tiles[siz + 22..siz + 26].copy_from_slice(&64_u32.to_be_bytes());
        negative_inputs.push(wrap_sycc_jp2(&multiple_tiles, 129, 65));
        let mut ihdr_mismatch = jp2.clone();
        let ihdr = box_offset(&ihdr_mismatch, container::boxes::IMAGE_HEADER);
        ihdr_mismatch[ihdr + 12..ihdr + 16].copy_from_slice(&128_u32.to_be_bytes());
        negative_inputs.push(ihdr_mismatch);
        for (method, enumerated) in [(2_u8, None), (4, None), (1, Some(99))] {
            let mut colour = jp2.clone();
            set_first_colour(&mut colour, method, enumerated);
            negative_inputs.push(colour);
        }
        let mut malformed_crg = original_raw.clone();
        let sot = marker_offset(&malformed_crg, codestream::Marker::Sot.code().to_be_bytes());
        let mut segment = codestream::Marker::Crg.code().to_be_bytes().to_vec();
        segment.extend_from_slice(&13_u16.to_be_bytes());
        segment.extend_from_slice(&[0; 11]);
        malformed_crg.splice(sot..sot, segment);
        negative_inputs.push(wrap_sycc_jp2(&malformed_crg, 129, 65));
        let mut misplaced_crg = original_raw.clone();
        let sot = marker_offset(&misplaced_crg, codestream::Marker::Sot.code().to_be_bytes());
        let sod = marker_offset(&misplaced_crg, codestream::Marker::Sod.code().to_be_bytes());
        let psot = u32::from_be_bytes(misplaced_crg[sot + 6..sot + 10].try_into().unwrap());
        let mut segment = codestream::Marker::Crg.code().to_be_bytes().to_vec();
        segment.extend_from_slice(&14_u16.to_be_bytes());
        segment.extend_from_slice(&[0; 12]);
        misplaced_crg[sot + 6..sot + 10]
            .copy_from_slice(&(psot + u32::try_from(segment.len()).unwrap()).to_be_bytes());
        misplaced_crg.splice(sod..sod, segment);
        negative_inputs.push(wrap_sycc_jp2(&misplaced_crg, 129, 65));
        let mut jph = Vec::new();
        container::write_signature_box(&mut jph).unwrap();
        container::write_file_type_box(&mut jph, container::ContainerKind::Jph, 0, &[]).unwrap();
        container::write_contiguous_codestream_box(&mut jph, &original_raw).unwrap();
        negative_inputs.push(jph);
        let mut truncated = jp2.clone();
        truncated.truncate(truncated.len() - 3);
        negative_inputs.push(truncated);
        let mut missing_eoc = original_raw.clone();
        missing_eoc.truncate(missing_eoc.len() - 2);
        negative_inputs.push(wrap_sycc_jp2(&missing_eoc, 129, 65));
        let mut trailing_codestream = original_raw.clone();
        trailing_codestream.push(0);
        negative_inputs.push(wrap_sycc_jp2(&trailing_codestream, 129, 65));
        let mut bad_psot = original_raw.clone();
        let sot = marker_offset(&bad_psot, codestream::Marker::Sot.code().to_be_bytes());
        let psot = u32::from_be_bytes(bad_psot[sot + 6..sot + 10].try_into().unwrap());
        bad_psot[sot + 6..sot + 10].copy_from_slice(&(psot + 1).to_be_bytes());
        negative_inputs.push(wrap_sycc_jp2(&bad_psot, 129, 65));

        let info = decode_rendered_partial_info(&jp2, &admitted).unwrap();
        for (case, candidate) in negative_inputs.into_iter().enumerate() {
            let mut buffers = (0..3)
                .map(|component| vec![0x61 + component; 17 * 9])
                .collect::<Vec<_>>();
            {
                let mut planes = buffers
                    .iter_mut()
                    .map(|samples| PlaneMut::new(samples, 17, 9, 17, SampleFormat::U8).unwrap())
                    .collect::<Vec<_>>();
                let mut target = ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                };
                assert!(
                    decode_rendered_partial_into(&candidate, &mut target, &admitted).is_err(),
                    "negative rendered-partial input {case} was admitted"
                );
            }
            for (component, buffer) in buffers.iter().enumerate() {
                assert!(
                    buffer
                        .iter()
                        .all(|sample| *sample == 0x61 + component as u8)
                );
            }
        }

        let mut samples = vec![0x6d; 17 * 9 * 3];
        let wrong_info = ImageInfo {
            width: 16,
            ..ImageInfo::new(
                17,
                9,
                3,
                SampleFormat::U8,
                ColorModel::Rgb,
                ComponentLayout::Interleaved,
            )
            .unwrap()
        };
        {
            let mut target = ImageViewMut::Interleaved {
                info: &wrong_info,
                samples: &mut samples,
                stride_bytes: 17 * 3,
            };
            assert!(decode_rendered_partial_into(&jp2, &mut target, &admitted).is_err());
        }
        assert!(samples.iter().all(|sample| *sample == 0x6d));
    }

    fn ht_codestream(components: u16) -> Vec<u8> {
        let info = ImageInfo::new(
            5,
            3,
            components,
            SampleFormat::U8,
            if components == 1 {
                ColorModel::Grayscale
            } else {
                ColorModel::Rgb
            },
            ComponentLayout::Planar,
        )
        .unwrap();
        let buffers = (0..components)
            .map(|component| {
                (0..15)
                    .map(|index| u8::try_from(index * 7 + usize::from(component)).unwrap())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let planes = buffers
            .iter()
            .map(|samples| Plane::new(samples, 5, 3, 5, SampleFormat::U8).unwrap())
            .collect::<Vec<_>>();
        encode_htj2k(
            ImageView::Planar {
                info: &info,
                planes: &planes,
            },
            &Htj2kEncodeOptions::default(),
        )
        .unwrap()
    }

    fn valid_jph(components: u16) -> Vec<u8> {
        wrap_jph(&ht_codestream(components), 5, 3, components, 7, None)
    }

    #[test]
    fn htmix_reaches_only_the_general_path() {
        fn unsupported<T>(result: Result<T>) {
            assert!(matches!(result, Err(J2kError::Unsupported { .. })));
        }
        let samples = (0_u8..64).collect::<Vec<_>>();
        let base = codestream::encode_htj2k_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
            width: 8,
            height: 8,
            samples: &samples,
            stride_bytes: 8,
        })
        .unwrap();
        let options = DecodeOptions {
            mode: DecodeMode::Components,
            ..DecodeOptions::default()
        };
        let info = decode_shape(&base, &options).unwrap().image_info().unwrap();
        let mut workspace = Htj2kDecodeWorkspace::new();
        // Each declaration is served by the general Part 1 path alone, and only
        // for a raw codestream: the native HTJ2K routes stay HTONLY, and JP2
        // and JPH presentation of HTJ2K codestreams belongs to a later phase.
        // The HTONLY encoder's code-blocks are HT, so a declaration that reads
        // them as classic decodes other samples or fails as damaged data, and
        // a mixed declaration reads them as classic because their first
        // length field is too short to signal HT (Part 15 A.4).
        for (capability, style, raw_outcome) in [
            (0x8000_u16, 0x00, Some(false)),
            (0x8000, 0x40, Some(true)),
            (0xc000, 0x00, Some(false)),
            (0xc000, 0x40, Some(true)),
            (0xc000, 0xc0, Some(false)),
            (0xe000, 0xfa, None),
            (0x0000, 0xc0, Some(true)),
        ] {
            let mut raw = base.clone();
            let cap = marker_offset(&raw, [0xff, 0x50]);
            raw[cap + 8..cap + 10].copy_from_slice(&capability.to_be_bytes());
            let cod = marker_offset(&raw, [0xff, 0x52]);
            raw[cod + 12] = style;
            assert_eq!(
                inspect(&raw, &InspectOptions::default()).unwrap().support,
                SupportStatus::Supported
            );
            for mode in [DecodeMode::Components, DecodeMode::Rendered] {
                let request = DecodeOptions {
                    mode,
                    ..options.clone()
                };
                match raw_outcome {
                    Some(exact) => {
                        assert!(general_part1_serves_decode(&raw, &request));
                        let image = decode(&raw, &request).unwrap();
                        assert_eq!(planar_bytes(&image)[0] == samples, exact);
                    }
                    None => assert!(general_part1_refuses_decode_data(&raw, &request)),
                }
            }
            let partial = PartialDecodeOptions::default();
            match raw_outcome {
                Some(_) => assert!(general_part1_serves_partial(&raw, &partial)),
                None => assert!(general_part1_refuses_partial_data(&raw, &partial)),
            }
            assert!(
                decode_htj2k_with_workspace(&raw, &options, &mut workspace)
                    .unwrap()
                    .is_none()
            );
            assert!(
                decode_htj2k_cleanup_vlc_output_probe_with_workspace(
                    &raw,
                    &options,
                    &mut workspace
                )
                .unwrap()
                .is_none()
            );
            for input in [
                wrap_jph(&raw, 8, 8, 1, 7, None),
                wrap_jp2(&raw, 8, 8, 1, 7, None),
            ] {
                let metadata = inspect(&input, &InspectOptions::default()).unwrap();
                assert!(matches!(
                    metadata.support,
                    SupportStatus::Unsupported { .. }
                ));
                unsupported(decode(&input, &options));
                unsupported(decode_shape(&input, &options));
                for mode in [DecodeMode::Components, DecodeMode::Rendered] {
                    unsupported(decode(
                        &input,
                        &DecodeOptions {
                            mode,
                            ..options.clone()
                        },
                    ));
                    unsupported(decode(
                        &input,
                        &DecodeOptions {
                            mode,
                            allow_best_effort_backend_decode: true,
                            ..options.clone()
                        },
                    ));
                }
                assert!(
                    decode_htj2k_with_workspace(&input, &options, &mut workspace)
                        .unwrap()
                        .is_none()
                );
                assert!(
                    decode_htj2k_cleanup_vlc_output_probe_with_workspace(
                        &input,
                        &options,
                        &mut workspace
                    )
                    .unwrap()
                    .is_none()
                );
                let mut incremental = IncrementalDecoder::new();
                for chunk in input.chunks(13) {
                    incremental.feed(chunk);
                }
                assert!(matches!(
                    incremental
                        .inspect(&InspectOptions::default())
                        .unwrap()
                        .support,
                    SupportStatus::Unsupported { .. }
                ));
                unsupported(incremental.decode(&options));

                for partial in [
                    PartialDecodeOptions::default(),
                    PartialDecodeOptions {
                        components: ComponentSelection::Indices(vec![0]),
                        region: Some(Region {
                            x: 1,
                            y: 1,
                            width: 4,
                            height: 4,
                        }),
                        ..PartialDecodeOptions::default()
                    },
                    PartialDecodeOptions {
                        components: ComponentSelection::Indices(vec![0]),
                        resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                        ..PartialDecodeOptions::default()
                    },
                ] {
                    unsupported(decode_partial(&input, &partial));
                    unsupported(decode_partial_info(&input, &partial));
                    unsupported(decode_partial_component_info(&input, &partial));
                    unsupported(incremental.decode_partial(&partial));
                    unsupported(prepare_part1_decode(&input, &partial));
                    unsupported(decode_rendered_partial(&input, &partial));
                    unsupported(decode_rendered_partial_info(&input, &partial));
                    let mut storage = vec![0xa7; 10 * 8];
                    {
                        let mut planes =
                            [PlaneMut::new(&mut storage, 8, 8, 10, SampleFormat::U8).unwrap()];
                        let mut target = ImageViewMut::Planar {
                            info: &info,
                            planes: &mut planes,
                        };
                        unsupported(decode_into(&input, &mut target, &options));
                        unsupported(decode_into_with_workspace(
                            &input,
                            &mut target,
                            &options,
                            &mut Part1DecodeWorkspace::new(),
                        ));
                        unsupported(decode_partial_into(&input, &mut target, &partial));
                        unsupported(decode_partial_into_with_workspace(
                            &input,
                            &mut target,
                            &partial,
                            &mut Part1DecodeWorkspace::new(),
                        ));
                        unsupported(decode_rendered_partial_into(&input, &mut target, &partial));
                    }
                    assert!(storage.iter().all(|sample| *sample == 0xa7));
                }
            }
        }
        // Reuse after declines must leave the admitted HTONLY route intact.
        assert_eq!(
            planar_bytes(
                &decode_htj2k_with_workspace(&base, &options, &mut workspace)
                    .unwrap()
                    .unwrap()
            )[0],
            samples
        );
    }

    #[test]
    fn invalid_mixed_signalling_precedes_unsupported_disposition() {
        let base = ht_codestream(1);
        for (capability, style) in [
            (0x8000_u16, 0xc0),
            (0xc000, 0xc1),
            (0xc000, 0xc4),
            (0x4000, 0x40),
        ] {
            let mut raw = base.clone();
            let cap = marker_offset(&raw, [0xff, 0x50]);
            raw[cap + 8..cap + 10].copy_from_slice(&capability.to_be_bytes());
            let cod = marker_offset(&raw, [0xff, 0x52]);
            raw[cod + 12] = style;
            for input in [
                raw.clone(),
                wrap_jph(&raw, 5, 3, 1, 7, None),
                wrap_jp2(&raw, 5, 3, 1, 7, None),
            ] {
                assert!(matches!(
                    inspect(&input, &InspectOptions::default()),
                    Err(J2kError::InvalidInput { .. })
                ));
                assert!(matches!(
                    decode(&input, &DecodeOptions::default()),
                    Err(J2kError::InvalidInput { .. })
                ));
                assert!(matches!(
                    decode_shape(&input, &DecodeOptions::default()),
                    Err(J2kError::InvalidInput { .. })
                ));
                assert!(matches!(
                    decode_partial(&input, &PartialDecodeOptions::default()),
                    Err(J2kError::InvalidInput { .. })
                ));
                assert!(matches!(
                    decode_htj2k_with_workspace(
                        &input,
                        &DecodeOptions::default(),
                        &mut Htj2kDecodeWorkspace::new()
                    ),
                    Err(J2kError::InvalidInput { .. })
                ));
                let info = decode(&base, &DecodeOptions::default()).unwrap().info;
                let mut storage = vec![0x5d; 7 * 3];
                {
                    let mut planes =
                        [PlaneMut::new(&mut storage, 5, 3, 7, SampleFormat::U8).unwrap()];
                    let mut target = ImageViewMut::Planar {
                        info: &info,
                        planes: &mut planes,
                    };
                    assert!(matches!(
                        decode_into(&input, &mut target, &DecodeOptions::default()),
                        Err(J2kError::InvalidInput { .. })
                    ));
                    assert!(matches!(
                        decode_partial_into(&input, &mut target, &PartialDecodeOptions::default()),
                        Err(J2kError::InvalidInput { .. })
                    ));
                }
                assert!(storage.iter().all(|sample| *sample == 0x5d));
            }
        }
    }

    #[test]
    fn jph_validates_every_complete_htj2k_codestream() {
        let raw = ht_codestream(1);
        let mut multiple = valid_jph(1);
        container::write_contiguous_codestream_box(&mut multiple, &raw).unwrap();
        let metadata = inspect(&multiple, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.container.unwrap().codestream_count, 2);
        assert!(matches!(
            metadata.support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::ContainerBox,
                ..
            }
        ));

        let mut non_ht_secondary = valid_jph(1);
        container::write_contiguous_codestream_box(&mut non_ht_secondary, &codestream(1)).unwrap();
        assert!(matches!(
            inspect(&non_ht_secondary, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("box 1") && message.contains("HTJ2K")
        ));

        let mut incomplete_secondary = valid_jph(1);
        container::write_contiguous_codestream_box(
            &mut incomplete_secondary,
            &raw[..raw.len() - 2],
        )
        .unwrap();
        assert!(inspect(&incomplete_secondary, &InspectOptions::default()).is_err());

        let mut trailing_primary = valid_jph(1);
        let codestream_offset =
            box_offset(&trailing_primary, container::boxes::CONTIGUOUS_CODESTREAM);
        let old_len = u32::from_be_bytes(
            trailing_primary[codestream_offset..codestream_offset + 4]
                .try_into()
                .unwrap(),
        );
        trailing_primary[codestream_offset..codestream_offset + 4]
            .copy_from_slice(&(old_len + 1).to_be_bytes());
        trailing_primary.push(0);
        assert!(matches!(
            inspect(&trailing_primary, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("ending at EOC")
        ));
    }

    #[test]
    fn jph_header_fields_match_the_first_codestream_siz() {
        let mut base = valid_jph(1);
        set_first_colour(&mut base, 4, None);
        let image_header = box_offset(&base, container::boxes::IMAGE_HEADER);
        for (field, bytes, fragment) in [
            (8_usize, 4_u32.to_be_bytes().to_vec(), "height"),
            (12, 6_u32.to_be_bytes().to_vec(), "width"),
            (16, 2_u16.to_be_bytes().to_vec(), "component count"),
            (18, vec![8], "precision"),
        ] {
            let mut candidate = base.clone();
            candidate[image_header + field..image_header + field + bytes.len()]
                .copy_from_slice(&bytes);
            assert!(matches!(
                inspect(&candidate, &InspectOptions::default()),
                Err(J2kError::InvalidInput { offset: Some(offset), message })
                    if offset == (image_header + field) as u64 && message.contains(fragment)
            ));
        }

        let rgb = ht_codestream(3);
        let varying = wrap_jph(&rgb, 5, 3, 3, 255, Some(&[7, 7, 7]));
        inspect(&varying, &InspectOptions::default()).unwrap();
        let bits = box_offset(&varying, container::boxes::BITS_PER_COMPONENT);
        let mut mismatch = varying;
        mismatch[bits + 9] = 8;
        assert!(matches!(
            inspect(&mismatch, &InspectOptions::default()),
            Err(J2kError::InvalidInput { offset: Some(offset), message })
                if offset == (bits + 9) as u64 && message.contains("entry 1")
        ));
    }

    #[test]
    fn invalid_jph_precedes_unsupported_presentation_and_is_atomic() {
        let mut unsupported_presentation = valid_jph(1);
        append_valid_optional_presentation(
            &mut unsupported_presentation,
            container::boxes::PALETTE,
        );
        assert!(matches!(
            inspect(&unsupported_presentation, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::ContainerBox,
                ..
            }
        ));

        let file_type = box_offset(&unsupported_presentation, container::boxes::FILE_TYPE);
        unsupported_presentation[file_type + 12..file_type + 16]
            .copy_from_slice(&1_u32.to_be_bytes());
        assert!(matches!(
            inspect(&unsupported_presentation, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. }) if message.contains("minor version")
        ));

        let mut invalid_header = valid_jph(1);
        let image_header = box_offset(&invalid_header, container::boxes::IMAGE_HEADER);
        invalid_header[image_header + 12..image_header + 16].copy_from_slice(&6_u32.to_be_bytes());
        for result in [
            inspect(&invalid_header, &InspectOptions::default()).map(|_| ()),
            decode_shape(&invalid_header, &DecodeOptions::default()).map(|_| ()),
            decode(&invalid_header, &DecodeOptions::default()).map(|_| ()),
            IncrementalDecoder {
                buffer: invalid_header.clone(),
            }
            .inspect(&InspectOptions::default())
            .map(|_| ()),
        ] {
            assert!(matches!(result, Err(J2kError::InvalidInput { .. })));
        }

        let mut invalid_optional = valid_jph(1);
        append_jp2_header_child(
            &mut invalid_optional,
            presentation_box(
                container::boxes::CHANNEL_DEFINITION,
                &[0, 1, 0, 0, 0, 1, 0, 0],
            ),
        );
        assert!(matches!(
            inspect(&invalid_optional, &InspectOptions::default()),
            Err(J2kError::InvalidInput { message, .. })
                if message.contains("required colour")
        ));

        let info = ImageInfo::new(
            5,
            3,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut samples = vec![0x6d; 15];
        {
            let plane = PlaneMut::new(&mut samples, 5, 3, 5, SampleFormat::U8).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(&invalid_optional, &mut target, &DecodeOptions::default()),
                Err(J2kError::InvalidInput { .. })
            ));
        }
        assert!(samples.iter().all(|sample| *sample == 0x6d));
    }
}

/// Convenient result alias for all public core operations.
pub type Result<T> = core::result::Result<T, J2kError>;

/// High-level container or codestream family detected from input bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputFormat {
    /// JP2 container with Part 1 codestream payload.
    Jp2,
    /// Raw JPEG 2000 Part 1 codestream.
    J2kCodestream,
    /// JPH container with HTJ2K payload.
    Jph,
    /// Raw HTJ2K codestream.
    Htj2kCodestream,
    /// Input family has not been classified yet.
    Unknown,
}

/// Output family requested by encode calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutputFormat {
    /// JP2 container with deterministic baseline metadata.
    Jp2,
    /// Raw JPEG 2000 Part 1 codestream.
    J2kCodestream,
}

/// Byte order used by multi-byte samples in caller-owned buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleEndian {
    /// Least-significant byte first.
    Little,
    /// Most-significant byte first.
    Big,
}

/// Pixel sample interpretation for one component plane.
///
/// `byte_order` is `None` for one-byte samples and must be `Some` for
/// multi-byte caller-owned sample buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleFormat {
    /// Declared component precision, distinct from storage width. Constructors
    /// accept 1–38 bits; codec profiles admit narrower subsets.
    pub bits_per_sample: u8,
    /// Whether the component's numerical samples are signed.
    pub signed: bool,
    /// Explicit storage order for multi-byte samples; `None` for one-byte samples.
    pub byte_order: Option<SampleEndian>,
}

impl SampleFormat {
    pub const U8: Self = Self {
        bits_per_sample: 8,
        signed: false,
        byte_order: None,
    };

    pub const U16_LE: Self = Self {
        bits_per_sample: 16,
        signed: false,
        byte_order: Some(SampleEndian::Little),
    };

    pub const U16_BE: Self = Self {
        bits_per_sample: 16,
        signed: false,
        byte_order: Some(SampleEndian::Big),
    };

    pub const I16_LE: Self = Self {
        bits_per_sample: 16,
        signed: true,
        byte_order: Some(SampleEndian::Little),
    };

    pub const I16_BE: Self = Self {
        bits_per_sample: 16,
        signed: true,
        byte_order: Some(SampleEndian::Big),
    };

    pub const U32_LE: Self = Self {
        bits_per_sample: 32,
        signed: false,
        byte_order: Some(SampleEndian::Little),
    };

    pub const U32_BE: Self = Self {
        bits_per_sample: 32,
        signed: false,
        byte_order: Some(SampleEndian::Big),
    };

    pub const I32_LE: Self = Self {
        bits_per_sample: 32,
        signed: true,
        byte_order: Some(SampleEndian::Little),
    };

    pub const I32_BE: Self = Self {
        bits_per_sample: 32,
        signed: true,
        byte_order: Some(SampleEndian::Big),
    };

    /// Storage bytes per sample: the precision rounded up to whole bytes, so
    /// 17- to 24-bit samples take three bytes and 25- to 32-bit samples four.
    /// A signed sample is sign-extended to its storage width.
    pub const fn bytes_per_sample(self) -> usize {
        (self.bits_per_sample as usize).div_ceil(8)
    }

    /// Construct a one-byte sample descriptor (1–8 bits).
    ///
    /// # Errors
    /// Returns [`J2kError::InvalidParameter`] for zero or multi-byte precision.
    /// Use [`Self::with_byte_order`] for multi-byte storage. Valid descriptors
    /// do not by themselves establish codec support.
    pub fn new(bits_per_sample: u8, signed: bool) -> Result<Self> {
        if bits_per_sample > 8 {
            return Err(J2kError::InvalidParameter {
                parameter: "bits_per_sample",
                message: "multi-byte sample formats require explicit byte order",
            });
        }

        Self::with_byte_order(bits_per_sample, signed, None)
    }

    /// Construct a 1–38-bit descriptor with explicit multi-byte storage order.
    ///
    /// # Errors
    /// Returns [`J2kError::InvalidParameter`] for precision outside 1–38,
    /// byte order on one-byte samples, or absent order on multi-byte samples.
    pub fn with_byte_order(
        bits_per_sample: u8,
        signed: bool,
        byte_order: Option<SampleEndian>,
    ) -> Result<Self> {
        if !(1..=38).contains(&bits_per_sample) {
            return Err(J2kError::InvalidParameter {
                parameter: "bits_per_sample",
                message: "JPEG 2000 component precision must be in 1..=38",
            });
        }
        if bits_per_sample <= 8 && byte_order.is_some() {
            return Err(J2kError::InvalidParameter {
                parameter: "byte_order",
                message: "one-byte sample formats must not declare byte order",
            });
        }
        if bits_per_sample > 8 && byte_order.is_none() {
            return Err(J2kError::InvalidParameter {
                parameter: "byte_order",
                message: "multi-byte sample formats require explicit byte order",
            });
        }

        Ok(Self {
            bits_per_sample,
            signed,
            byte_order,
        })
    }
}

/// Color model declared or inferred for an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColorModel {
    /// A single greyscale channel.
    Grayscale,
    /// Red, green and blue channels.
    Rgb,
    /// Red, green, blue and straight (unassociated) alpha for JP2 output.
    Rgba,
    /// Red, green, blue and premultiplied alpha for JP2 output: each colour
    /// sample is stored already multiplied by alpha over its maximum
    /// (ISO/IEC 15444-1 I.5.3.6). Samples are returned as stored.
    RgbaPremultiplied,
    /// Luma and chroma interpretation; rendered projection is profile-bounded.
    YCbCr,
    /// No inferred colour interpretation. For native eight-component lossless
    /// encoding, positions are independent unsigned U16 bands; decode with
    /// `DecodeMode::Components` preserves those positions.
    Unknown,
}

/// Memory layout used by decoded or caller-supplied image samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentLayout {
    /// One contiguous plane per component.
    Planar,
    /// One pixel-interleaved buffer, such as RGBRGB.
    Interleaved,
}

/// Semantic decode mode selected by callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeMode {
    /// Decode pixels as rendered/display channels for the declared image colour
    /// model. Mapped JP2 output is greyscale, RGB, or RGBA with straight or
    /// premultiplied alpha; greyscale with alpha repeats grey into RGB and
    /// preserves alpha unchanged. Each channel keeps its native precision.
    Rendered,
    /// Decode raw codestream component planes without applying display-only
    /// projection such as palette expansion, alpha handling, or color-managed
    /// rendering.
    Components,
}

/// Image geometry and sample model shared by metadata, decode, and encode APIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    /// Reference-image width. Native component widths may differ.
    pub width: u32,
    /// Reference-image height. Native component heights may differ.
    pub height: u32,
    /// Component/channel count for this image description.
    pub components: u16,
    /// Packed-image sample description; see [`ComponentInfo`] for native grids.
    pub sample_format: SampleFormat,
    /// Declared or inferred meaning, independent of storage layout.
    pub color_model: ColorModel,
    /// Plane-separated or pixel-interleaved storage.
    pub layout: ComponentLayout,
}

/// Geometry and sample model for one caller-visible output component.
///
/// `ImageInfo` remains the packed-image convenience description. Component
/// mode callers should use these descriptors when source components may have
/// different precision, signedness, origins, or sampling factors.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ComponentInfo {
    /// Source codestream component index, or `None` for a rendered channel
    /// produced by a transform or container projection.
    pub source_component: Option<u16>,
    /// Actual native-plane or rendered-channel width.
    pub width: u32,
    /// Actual native-plane or rendered-channel height.
    pub height: u32,
    /// Horizontal origin on this component's grid.
    pub x_origin: u32,
    /// Vertical origin on this component's grid.
    pub y_origin: u32,
    /// Source sampling separation relative to the reference grid.
    pub horizontal_separation: u8,
    /// Source sampling separation relative to the reference grid.
    pub vertical_separation: u8,
    /// This component's precision, signedness and storage byte order.
    pub sample_format: SampleFormat,
}

/// Raw Part 1 image and component properties inspected from a positioned
/// source without constructing a decode request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part1SourceInspection {
    pub image: ImageInfo,
    pub components: Vec<ComponentInfo>,
}

impl ImageInfo {
    /// Construct an image description with nonzero geometry and component count.
    ///
    /// This checks neither codec admission nor all sample/colour/layout
    /// combinations; encode/decode operations perform their own validation.
    ///
    /// # Errors
    /// Returns [`J2kError::InvalidParameter`] for zero width, height or components.
    pub fn new(
        width: u32,
        height: u32,
        components: u16,
        sample_format: SampleFormat,
        color_model: ColorModel,
        layout: ComponentLayout,
    ) -> Result<Self> {
        if width == 0 {
            return Err(J2kError::InvalidParameter {
                parameter: "width",
                message: "image width must be greater than zero",
            });
        }
        if height == 0 {
            return Err(J2kError::InvalidParameter {
                parameter: "height",
                message: "image height must be greater than zero",
            });
        }
        if components == 0 {
            return Err(J2kError::InvalidParameter {
                parameter: "components",
                message: "image must contain at least one component",
            });
        }

        Ok(Self {
            width,
            height,
            components,
            sample_format,
            color_model,
            layout,
        })
    }
}

/// Caller-owned immutable component plane.
///
/// Stride is in bytes and may include row padding. [`Plane::new`] requires at
/// least `stride_bytes * height` bytes, including the final row's padding.
/// Operations validate their own input extent: the bounded
/// [lossy HT encoder](https://github.com/emuella/emuella-j2k/blob/main/docs/ht-lossy-public-api.md)
/// also accepts directly constructed planes ending at the final active sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane<'a> {
    /// Borrowed byte storage, retained by its owner.
    pub samples: &'a [u8],
    /// Native plane width in samples.
    pub width: u32,
    /// Native plane height in rows.
    pub height: u32,
    /// Byte distance between row starts, at least one active row.
    pub stride_bytes: usize,
    /// Precision, signedness and byte order of stored samples.
    pub sample_format: SampleFormat,
}

impl<'a> Plane<'a> {
    /// Validate declared geometry, sample format, byte stride and capacity.
    ///
    /// # Errors
    /// Invalid declarations return [`J2kError::InvalidParameter`]; insufficient
    /// byte storage returns [`J2kError::BufferTooSmall`]. This does not establish
    /// admission of a complete encode request.
    pub fn new(
        samples: &'a [u8],
        width: u32,
        height: u32,
        stride_bytes: usize,
        sample_format: SampleFormat,
    ) -> Result<Self> {
        validate_plane(
            "plane",
            samples.len(),
            width,
            height,
            stride_bytes,
            sample_format,
        )?;
        Ok(Self {
            samples,
            width,
            height,
            stride_bytes,
            sample_format,
        })
    }
}

/// Caller-owned mutable component plane used by decode-into paths.
///
/// [`PlaneMut::new`] requires at least `stride_bytes * height` bytes; a consuming
/// operation also validates its own target contract. Mutable borrows prevent
/// access through the original buffer while the view remains in use.
#[derive(Debug, PartialEq, Eq)]
pub struct PlaneMut<'a> {
    /// Exclusively borrowed byte storage.
    pub samples: &'a mut [u8],
    /// Native plane width in samples.
    pub width: u32,
    /// Native plane height in rows.
    pub height: u32,
    /// Byte distance between row starts, including any padding.
    pub stride_bytes: usize,
    /// Must agree with the requested native component's discovered format.
    pub sample_format: SampleFormat,
}

impl<'a> PlaneMut<'a> {
    /// Validate the plane's declared storage before using it in a target.
    ///
    /// # Errors
    /// Invalid declarations return [`J2kError::InvalidParameter`]; insufficient
    /// byte storage returns [`J2kError::BufferTooSmall`]. Whole-target agreement
    /// with the decode request is checked by the operation.
    pub fn new(
        samples: &'a mut [u8],
        width: u32,
        height: u32,
        stride_bytes: usize,
        sample_format: SampleFormat,
    ) -> Result<Self> {
        validate_plane(
            "plane",
            samples.len(),
            width,
            height,
            stride_bytes,
            sample_format,
        )?;
        Ok(Self {
            samples,
            width,
            height,
            stride_bytes,
            sample_format,
        })
    }
}

/// Borrowed image view for caller-owned encode inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageView<'a> {
    /// One borrowed plane per component; `info.layout` must be planar.
    Planar {
        /// Whole-image description.
        info: &'a ImageInfo,
        /// Ordered immutable component planes.
        planes: &'a [Plane<'a>],
    },
    /// Pixel-interleaved borrowed samples; `info.layout` must be interleaved.
    Interleaved {
        /// Whole-image description.
        info: &'a ImageInfo,
        /// Sample bytes, with at least `stride_bytes * info.height` capacity.
        samples: &'a [u8],
        /// Byte distance between row starts, at least one packed row.
        stride_bytes: usize,
    },
}

/// Mutable caller-owned decode target.
///
/// Its variant selects execution layout. Match shape discovery to that layout
/// and use the resolved output description rather than inspection metadata.
/// Publication on failure is profile-specific; [`decode_into`] is not generally
/// transactional and may allocate private reconstruction storage.
#[derive(Debug, PartialEq, Eq)]
pub enum ImageViewMut<'a> {
    /// Ordered mutable component planes, which may have distinct native grids.
    Planar {
        /// Resolved output description with planar layout.
        info: &'a ImageInfo,
        /// One exclusive plane borrow per output component.
        planes: &'a mut [PlaneMut<'a>],
    },
    /// Pixel-interleaved mutable bytes in resolved component/channel order.
    Interleaved {
        /// Resolved output description with interleaved layout.
        info: &'a ImageInfo,
        /// At least `stride_bytes * info.height` bytes, including final padding.
        samples: &'a mut [u8],
        /// Byte distance between row starts, at least one active output row.
        stride_bytes: usize,
    },
}

/// Owned image returned by convenience full-decode APIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Whole/reference-image description, distinct from unequal native grids.
    pub info: ImageInfo,
    /// Per-plane/component descriptors in the same order as the decoded
    /// output. For interleaved rendered output these describe the interleaved
    /// channels.
    pub component_info: Vec<ComponentInfo>,
    /// Owned byte samples in the described output layout.
    pub data: ImageData,
}

/// Reusable scratch for selective Part 1 component decode into caller-owned
/// planar storage.
#[derive(Default)]
pub struct Part1DecodeWorkspace {
    codestream: codestream::Part1ComponentDecodeWorkspace,
    #[cfg(feature = "std")]
    lossy_ht_spatial_region: codestream::ht_lossy::LossyHtSpatialRegionWorkspace,
}

impl Part1DecodeWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    /// Coefficient slots retained for the largest selected code block.
    pub fn coefficient_capacity(&self) -> usize {
        self.codestream.coefficient_capacity()
    }

    /// Bytes retained for fragmented code-block segment assembly.
    pub fn segment_capacity(&self) -> usize {
        self.codestream.segment_capacity()
    }

    /// Transform scratch slots retained for the largest selected tile axis.
    pub fn transform_capacity(&self) -> usize {
        self.codestream.transform_capacity()
    }

    /// Largest retained full coefficient-plane capacity, in samples.
    pub fn full_coefficient_plane_capacity(&self) -> usize {
        self.codestream.full_coefficient_plane_capacity()
    }

    /// Largest retained full-transform workspace capacity, in samples.
    pub fn full_transform_scratch_capacity(&self) -> usize {
        self.codestream.full_transform_scratch_capacity()
    }

    /// Private worker workspaces retained by prepared parallel execution.
    pub fn parallel_worker_capacity(&self) -> usize {
        self.codestream.parallel_worker_capacity()
    }

    /// Capacity-based heap bytes retained by the complete workspace,
    /// including private parallel worker scratch.
    pub fn retained_heap_bytes(&self) -> u64 {
        let retained = self.codestream.retained_heap_bytes();
        #[cfg(feature = "std")]
        let retained = retained.saturating_add(self.lossy_ht_spatial_region.retained_heap_bytes());
        retained
    }

    /// Clear logical scratch lengths while retaining allocation capacity.
    pub fn clear(&mut self) {
        self.codestream.clear();
        #[cfg(feature = "std")]
        self.lossy_ht_spatial_region.clear();
    }

    /// Set the deterministic active-use ceiling for the bounded lossy HT
    /// spatial-region route. Already-retained capacity is not charged as use
    /// by a smaller follow-up request and is not released by changing this
    /// limit.
    #[cfg(feature = "std")]
    pub fn set_lossy_ht_spatial_region_memory_limit(&mut self, maximum_bytes: u64) {
        self.lossy_ht_spatial_region
            .set_maximum_bytes(maximum_bytes);
    }

    /// Current deterministic active-use ceiling for lossy HT spatial-region
    /// reconstruction.
    #[cfg(feature = "std")]
    pub fn lossy_ht_spatial_region_memory_limit(&self) -> u64 {
        self.lossy_ht_spatial_region.maximum_bytes()
    }
}

/// Reusable, structurally validated selective Part 1 decode plan.
///
/// The plan borrows its codestream bytes, retains packet topology and selected
/// code-block ranges, and may be executed repeatedly into different validated
/// planar targets without reparsing packet headers.
pub struct PreparedPart1Decode<'a> {
    info: ImageInfo,
    component_info: Vec<ComponentInfo>,
    codestream: codestream::PreparedPart1ComponentDecode<'a>,
}

impl PreparedPart1Decode<'_> {
    pub fn info(&self) -> &ImageInfo {
        &self.info
    }

    /// Exact native output descriptors in caller plane order.
    pub fn component_info(&self) -> &[ComponentInfo] {
        &self.component_info
    }
}

/// Diagnostic source components retained for reconstruction and transform
/// dependencies of a prepared Part 1 plan, independently of caller-visible
/// output selection.
///
/// Core-only diagnostic surface; the facade does not re-export it.
pub fn prepared_part1_reconstruction_component_indices<'p>(
    prepared: &'p PreparedPart1Decode<'_>,
) -> &'p [u16] {
    prepared.codestream.reconstruction_component_indices()
}

/// Diagnostic preparation counters for a prepared Part 1 plan.
///
/// Core-only profiling surface; the facade does not re-export it.
pub fn prepared_part1_preparation_timings(
    prepared: &PreparedPart1Decode<'_>,
) -> codestream::DecodeStageTimings {
    prepared.codestream.preparation_timings()
}

/// Diagnostic retained-memory accounting for a prepared Part 1 plan.
///
/// Core-only profiling surface; the facade does not re-export it.
pub fn prepared_part1_memory_accounting(
    prepared: &PreparedPart1Decode<'_>,
) -> codestream::PreparedPart1PlanMemory {
    prepared.codestream.memory_accounting()
}

/// Diagnostic parallel axis and worker count selected for a prepared Part 1 plan.
///
/// Core-only profiling surface; the facade does not re-export it.
pub fn prepared_part1_execution_parallelism(
    prepared: &PreparedPart1Decode<'_>,
) -> (codestream::DecodeParallelAxis, usize) {
    prepared.codestream.execution_parallelism()
}

/// Reusable std workspace for algorithmic HTJ2K decode.
///
/// This retains codestream-level HT scratch and coefficient storage across
/// calls to [`decode_htj2k_with_workspace`].
#[cfg(feature = "std")]
#[derive(Debug, Default)]
pub struct Htj2kDecodeWorkspace {
    codestream: codestream::HtCodestreamDecodeWorkspace,
}

/// Diagnostic HTJ2K cleanup-output prefix traversal result.
///
/// This is a benchmark/provenance surface for the in-progress real HT parser.
/// It reports cleanup-prefix parser progress only; it is not a decoded image and
/// does not imply general HTJ2K decode support.
#[doc(hidden)]
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Htj2kCleanupVlcOutputProbe {
    pub output_count: usize,
    pub significant_output_count: usize,
    pub significant_refinement_slot_mask_low64: u64,
    pub first_significant_output: Option<Htj2kCleanupVlcSignificantOutput>,
    pub coding_passes: u16,
    pub packet_missing_most_significant_bitplanes: u8,
    pub cleanup_bitplane: Option<u8>,
    pub materialized_coefficient_count: usize,
    pub materialized_coefficient_prefix: [i32; 4],
    /// Unsigned HT cleanup sign-magnitude coefficient prefix.
    ///
    /// Bit 31 carries the sign and bits 0..30 carry the centered magnitude.
    pub ht_sign_magnitude_coefficient_prefix: [u32; 4],
    pub reversible_transfer_qcd_guard_bits: Option<u8>,
    pub reversible_transfer_qcd_exponent: Option<u8>,
    pub reversible_transfer_k_max: Option<u8>,
    pub reversible_transfer_shift: Option<u8>,
    pub reversible_transfer_coefficient_prefix: Option<[i32; 4]>,
    pub reversible_transfer_sign_magnitude_coefficient_prefix: Option<[i32; 4]>,
    pub reversible_transfer_sample_prefix: Option<[u8; 4]>,
    pub reversible_transfer_nonzero_coefficient_slot_mask_low64: Option<u64>,
    pub first_vlc_lookup: Htj2kCleanupVlcFirstLookup,
    pub first_vlc_group: Htj2kCleanupVlcFirstGroup,
    pub scratch_words: usize,
    pub cleanup_progress: codestream::HtCodestreamVlcCleanupProgressSnapshot,
    pub segment_bit_progress: codestream::HtCodestreamVlcCleanupSegmentBitProgressSnapshot,
}

/// First standard-table VLC lookup made by the current HTJ2K cleanup-output
/// parser probe.
#[doc(hidden)]
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Htj2kCleanupVlcFirstLookup {
    pub context: u8,
    pub zero_context_mel_event: Option<bool>,
    pub prefix_bits_lsb: u8,
    pub table_word: u16,
    pub gated_table_word: u16,
    pub codeword_vlc_bits: u8,
    pub significance_bits: u8,
    pub embedded_magnitude_bits: u8,
    pub magnitude_exponent_reduction_bits: u8,
    pub u_offset: bool,
    pub next_initial_context: u8,
}

/// First cleanup VLC quad-group step made by the current HTJ2K cleanup-output
/// parser probe.
#[doc(hidden)]
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Htj2kCleanupVlcFirstGroup {
    pub first_quad_present_count: usize,
    pub first_quad_present_mask: u16,
    pub second_quad_present: bool,
    pub second_quad_present_count: usize,
    pub first_context: u8,
    pub first_zero_context_mel_event: Option<bool>,
    pub first_prefix_bits_lsb: u8,
    pub first_table_word: u16,
    pub first_gated_table_word: u16,
    pub first_codeword_vlc_bits: u8,
    pub first_significance_bits: u8,
    pub first_embedded_magnitude_bits: u8,
    pub first_magnitude_exponent_reduction_bits: u8,
    pub first_u_offset: bool,
    pub second_context: Option<u8>,
    pub second_zero_context_mel_event: Option<bool>,
    pub second_prefix_bits_lsb: Option<u8>,
    pub second_table_word: Option<u16>,
    pub second_gated_table_word: Option<u16>,
    pub second_codeword_vlc_bits: Option<u8>,
    pub second_significance_bits: Option<u8>,
    pub second_embedded_magnitude_bits: Option<u8>,
    pub second_magnitude_exponent_reduction_bits: Option<u8>,
    pub second_u_offset: Option<bool>,
    pub paired_uvlc_both_offsets_mel_event: Option<bool>,
    pub paired_uvlc_first: Option<u16>,
    pub paired_uvlc_second: Option<u16>,
    pub paired_uvlc_consumed_bits: Option<u8>,
    pub single_tail_u_value: Option<u16>,
}

/// Compact description of one significant HTJ2K cleanup-output record.
#[doc(hidden)]
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Htj2kCleanupVlcSignificantOutput {
    pub refinement_slot: usize,
    pub quad_slot: u8,
    pub magnitude_sign_bits: u16,
    pub magnitude_sign_value: u16,
    pub embedded_magnitude_bit: bool,
    pub magnitude_exponent_reduction: bool,
    /// Unsigned HT cleanup sign-magnitude coefficient, when materialized.
    ///
    /// Bit 31 carries the sign and bits 0..30 carry the centered magnitude.
    pub ht_sign_magnitude_coefficient: Option<u32>,
    pub reversible_transfer_coefficient: Option<i32>,
    pub reversible_transfer_sample: Option<u8>,
}

/// Owned sample buffers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageData {
    /// Ordered tightly packed component planes; native size follows
    /// [`Image::component_info`], which can differ from reference-image size.
    Planes(Vec<Vec<u8>>),
    /// Tightly packed pixel-interleaved samples in output component order.
    Interleaved(Vec<u8>),
}

/// Container and codestream metadata available without image allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metadata {
    /// Detected container/codestream family.
    pub format: InputFormat,
    /// Input image description when available, not resolved rendered output.
    pub image: Option<ImageInfo>,
    /// Parsed coding properties when available.
    pub codestream: Option<CodestreamInfo>,
    /// Container properties when the input is a container.
    pub container: Option<ContainerInfo>,
    /// Inspection's bounded classification, not approval of every later request.
    pub support: SupportStatus,
    /// Selected raw records when preservation is enabled.
    pub records: Vec<MetadataRecord>,
}

/// Resolved output shape for a full-image decode request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeShape {
    /// Resolved reference/output image width; native grid widths may differ.
    pub width: u32,
    /// Resolved reference/output image height; native grid heights may differ.
    pub height: u32,
    /// Component count in the source codestream, before selection/presentation.
    pub codestream_components: u16,
    /// Rendered channel count, or native component count before selection.
    pub colour_channels: u16,
    /// Actual output component/channel count to use for uniform packed sizing.
    pub output_components: u16,
    /// Resolved packed sample precision, signedness and storage order.
    pub sample_format: SampleFormat,
    /// Requested output storage layout.
    pub layout: ComponentLayout,
    /// Resolved sample byte order; agrees with `sample_format.byte_order`.
    pub byte_order: Option<SampleEndian>,
    /// Resolved native or rendered colour interpretation.
    pub color_model: ColorModel,
    /// Native component or rendered request that produced this shape.
    pub mode: DecodeMode,
}

impl DecodeShape {
    fn image_info(&self) -> Result<ImageInfo> {
        ImageInfo::new(
            self.width,
            self.height,
            self.output_components,
            self.sample_format,
            self.color_model,
            self.layout,
        )
    }
}

/// Codestream-level fields that can be reported before full decode.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodestreamInfo {
    pub kind: CodestreamKind,
    pub tile_grid: Option<TileGrid>,
    pub progression_order: Option<ProgressionOrder>,
    pub transform: Option<WaveletTransform>,
    pub entropy_coder: Option<EntropyCoder>,
}

/// Raw codestream family reported by inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodestreamKind {
    /// JPEG 2000 Part 1 codestream.
    J2k,
    /// HTJ2K codestream.
    Htj2k,
}

impl CodestreamKind {
    fn from_codestream(kind: codestream::CodestreamKind) -> Self {
        match kind {
            codestream::CodestreamKind::J2k => Self::J2k,
            codestream::CodestreamKind::Htj2k => Self::Htj2k,
        }
    }
}

/// JP2/JPH container fields relevant to support classification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContainerInfo {
    pub brand: Option<String>,
    pub compatible_brands: Vec<String>,
    pub codestream_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileGrid {
    pub tile_width: u32,
    pub tile_height: u32,
    pub tile_origin_x: u32,
    pub tile_origin_y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressionOrder {
    Lrcp,
    Rlcp,
    Rpcl,
    Pcrl,
    Cprl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WaveletTransform {
    Reversible53,
    Irreversible97,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntropyCoder {
    ClassicTier1,
    HtBlockCoding,
}

/// Preserved metadata blocks whose semantics may be owned by later features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataRecord {
    pub kind: MetadataKind,
    pub label: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MetadataKind {
    Xml,
    Uuid,
    UnknownBox,
    UnknownMarker,
}

/// Inspection's classification of the parsed input against implemented profiles.
///
/// This is separate from whether a particular mode, component selection, layout
/// or partial request is admitted, and from successful packet reconstruction.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SupportStatus {
    /// An implemented bounded decode path was recognised.
    Supported,
    /// Structure was inspected but a feature lies outside the classification.
    Unsupported {
        /// Broad unsupported-feature category.
        feature: UnsupportedFeature,
        /// Human-readable explanation, not a stable parsing contract.
        detail: String,
    },
    /// No supported/unsupported determination was made, including when disabled.
    Unknown {
        /// Human-readable explanation.
        detail: String,
    },
}

impl SupportStatus {
    /// True when `decode` may attempt the input with default support gating.
    pub fn permits_decode(&self) -> bool {
        matches!(self, Self::Supported)
    }
}

/// Named unsupported features used by errors and metadata classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnsupportedFeature {
    /// Input container/codestream family or profile.
    InputFormat,
    /// Requested encoded output family.
    OutputFormat,
    /// Container box or presentation structure.
    ContainerBox,
    /// Codestream marker construct.
    MarkerSegment,
    /// Packet progression outside the selected route.
    ProgressionOrder,
    /// Transform or decomposition request outside the selected route.
    WaveletTransform,
    /// Entropy-coding mode outside the selected route.
    EntropyCoder,
    /// Colour interpretation or projection outside the selected route.
    ColorModel,
    /// Component/storage request combination outside the selected route.
    ComponentLayout,
    /// Regional, tile or reduced request outside the selected route.
    PartialDecodeMode,
    /// Incremental-input operation outside the selected route.
    IncrementalInput,
}

/// Caller-selected resource budgets for one decode request.
///
/// A budget can only lower the decoder's built-in caps: a larger value is
/// accepted, but the built-in caps still apply. Each budget is checked from
/// inspected headers and the request before decode work or output allocation
/// begins. Start from `Default::default()`, which keeps the built-in bounds,
/// and use the `with_<field>` setters; later releases may add budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeLimits {
    /// Maximum total output samples across every selected component (native
    /// mode) or rendered channel, after region, tile and resolution
    /// reduction: each plane's width × height, summed. Rendered channels are
    /// counted on the reference grid, with at least one channel per codestream
    /// component. Zero is invalid. Exceeding the budget returns
    /// [`J2kError::LimitExceeded`]. Defaults to
    /// [`Self::BUILT_IN_MAX_OUTPUT_SAMPLES`].
    pub max_output_samples: u64,
}

impl DecodeLimits {
    /// Built-in total decode-sample cap and the default `max_output_samples`.
    /// Routes also keep their own narrower built-in per-component caps.
    pub const BUILT_IN_MAX_OUTPUT_SAMPLES: u64 = 256 * 1024 * 1024;

    /// Returns these limits with `max_output_samples` replaced.
    #[must_use]
    pub fn with_max_output_samples(mut self, max_output_samples: u64) -> Self {
        self.max_output_samples = max_output_samples;
        self
    }

    /// Validate the budget and return it only when it lowers the built-in cap.
    /// Default and larger budgets leave the existing built-in checks in sole
    /// charge, so default requests keep their established behaviour.
    fn lowered_max_output_samples(&self) -> Result<Option<u64>> {
        if self.max_output_samples == 0 {
            return Err(J2kError::InvalidParameter {
                parameter: "max_output_samples",
                message: "maximum output samples must be at least one",
            });
        }
        Ok(
            (self.max_output_samples < Self::BUILT_IN_MAX_OUTPUT_SAMPLES)
                .then_some(self.max_output_samples),
        )
    }
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_output_samples: Self::BUILT_IN_MAX_OUTPUT_SAMPLES,
        }
    }
}

/// Full-image decode parameters.
///
/// Defaults select rendered, all-component, all-layer, planar output with no
/// best-effort attempt and the built-in [`DecodeLimits`]. Component selection
/// and positive quality-layer limits require component mode and their
/// separately admitted profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodeOptions {
    /// Permit legacy callers to request a native best-effort decode attempt
    /// after metadata inspection has classified an input as outside the
    /// supported `emuella-j2k` contract.
    ///
    /// This is a compatibility flag only. It does not route to a third-party
    /// codec, may still fail with `Unsupported`, and does not make the input
    /// part of the supported decode matrix. JPH, raw HTJ2K, and unknown formats
    /// are not enabled by this option.
    pub allow_best_effort_backend_decode: bool,
    /// Native sample meaning or bounded rendered presentation.
    pub mode: DecodeMode,
    /// All source components, or a non-empty unique in-range ordered selection.
    pub requested_components: ComponentSelection,
    /// Maximum number of leading quality layers to reconstruct. `None`
    /// reconstructs every layer. Existing admitted one-layer profiles clamp
    /// any positive limit to their complete output. Genuine truncation is
    /// currently bounded to the raw, full-image, planar, single-component
    /// two-layer LRCP profile, where values at or above two clamp to complete.
    pub max_quality_layers: Option<u16>,
    /// Owned output layout; [`decode_into`] instead derives layout from its target.
    pub target_layout: ComponentLayout,
    /// Caller resource budgets, checked before decode work begins. Shape
    /// discovery applies them too, so it agrees with execution.
    pub limits: DecodeLimits,
}

impl DecodeOptions {
    /// Returns these options with `mode` replaced.
    #[must_use]
    pub fn with_mode(mut self, mode: DecodeMode) -> Self {
        self.mode = mode;
        self
    }

    /// Returns these options with `requested_components` replaced.
    #[must_use]
    pub fn with_requested_components(mut self, requested_components: ComponentSelection) -> Self {
        self.requested_components = requested_components;
        self
    }

    /// Returns these options with `max_quality_layers` replaced.
    #[must_use]
    pub fn with_max_quality_layers(mut self, max_quality_layers: Option<u16>) -> Self {
        self.max_quality_layers = max_quality_layers;
        self
    }

    /// Returns these options with `target_layout` replaced.
    #[must_use]
    pub fn with_target_layout(mut self, target_layout: ComponentLayout) -> Self {
        self.target_layout = target_layout;
        self
    }

    /// Returns these options with `allow_best_effort_backend_decode` replaced.
    #[must_use]
    pub fn with_allow_best_effort_backend_decode(
        mut self,
        allow_best_effort_backend_decode: bool,
    ) -> Self {
        self.allow_best_effort_backend_decode = allow_best_effort_backend_decode;
        self
    }

    /// Returns these options with `limits` replaced.
    #[must_use]
    pub fn with_limits(mut self, limits: DecodeLimits) -> Self {
        self.limits = limits;
        self
    }
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            allow_best_effort_backend_decode: false,
            mode: DecodeMode::Rendered,
            requested_components: ComponentSelection::All,
            max_quality_layers: None,
            target_layout: ComponentLayout::Planar,
            limits: DecodeLimits::default(),
        }
    }
}

fn validate_max_quality_layers(mode: DecodeMode, max_layers: Option<u16>) -> Result<()> {
    if max_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    if max_layers.is_some() && mode != DecodeMode::Components {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "maximum quality-layer selection is available only in component mode",
        ));
    }
    Ok(())
}

fn validate_max_quality_layer_profile(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if options.max_quality_layers.is_none() {
        return Ok(());
    }
    let codestream_bytes = primary_part1_codestream_bytes(input, metadata)?.ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "maximum quality-layer selection is currently available only for Part 1 J2K and JP2 component decode",
        )
    })?;
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|style| style.layers == 1)
    {
        return Ok(());
    }
    if metadata.format != InputFormat::J2kCodestream
        || options.target_layout != ComponentLayout::Planar
        || !(matches!(&options.requested_components, ComponentSelection::All)
            || matches!(&options.requested_components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16]))
        || !codestream::is_supported_part1_native_quality_layer_component_profile(&parsed)
    {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "maximum quality-layer selection requires the bounded raw single-component two-layer LRCP profile with full planar output",
        ));
    }
    Ok(())
}

fn validate_partial_quality_layer_profile(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<()> {
    if options.max_quality_layers.is_none() {
        return Ok(());
    }
    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(());
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|style| style.layers == 1)
    {
        return Ok(());
    }
    let exact_component = matches!(&options.components, ComponentSelection::All)
        || matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16]);
    if metadata.format != InputFormat::J2kCodestream
        || options.region.is_some()
        || options.tile.is_some()
        || options.resolution != ResolutionLevel::Full
        || options.target_layout != ComponentLayout::Planar
        || !exact_component
        || !codestream::is_supported_part1_native_quality_layer_component_profile(&parsed)
    {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "maximum quality-layer selection requires the bounded raw single-component two-layer LRCP profile with full planar output",
        ));
    }
    Ok(())
}

#[cfg(feature = "std")]
impl Htj2kDecodeWorkspace {
    /// Create an empty reusable algorithmic HTJ2K decode workspace.
    pub fn new() -> Self {
        Self {
            codestream: codestream::HtCodestreamDecodeWorkspace::new(),
        }
    }

    /// Number of reusable HT coefficient slots currently retained.
    pub fn coefficient_len(&self) -> usize {
        self.codestream.coefficient_len()
    }

    /// Number of reusable HT side-buffer scratch words currently retained.
    pub fn scratch_len(&self) -> usize {
        self.codestream.scratch_len()
    }
}

/// Metadata parse parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InspectOptions {
    /// Retain selected raw metadata records. Default `true`; disabling this
    /// does not bypass structural validation or remove parsed image properties.
    pub preserve_raw_metadata: bool,
    /// Compute the bounded decode classification. Default `true`; `false`
    /// returns [`SupportStatus::Unknown`], not an approval.
    pub classify_support: bool,
    /// Pre-flight budget. A lowered `max_output_samples` rejects an input
    /// whose full-resolution, all-component native output would exceed it,
    /// counted from headers. The default checks nothing beyond today's
    /// inspection.
    pub limits: DecodeLimits,
}

impl InspectOptions {
    /// Returns these options with `preserve_raw_metadata` replaced.
    #[must_use]
    pub fn with_preserve_raw_metadata(mut self, preserve_raw_metadata: bool) -> Self {
        self.preserve_raw_metadata = preserve_raw_metadata;
        self
    }

    /// Returns these options with `classify_support` replaced.
    #[must_use]
    pub fn with_classify_support(mut self, classify_support: bool) -> Self {
        self.classify_support = classify_support;
        self
    }

    /// Returns these options with `limits` replaced.
    #[must_use]
    pub fn with_limits(mut self, limits: DecodeLimits) -> Self {
        self.limits = limits;
        self
    }
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            preserve_raw_metadata: true,
            classify_support: true,
            limits: DecodeLimits::default(),
        }
    }
}

/// Encode parameters for profile-bounded Part 1 output.
///
/// Defaults select JP2, LRCP, reversible 5/3, lossless, zero levels, no explicit
/// tiling and no supplied metadata. Exposed enum values do not establish support
/// for every combination. The target-rate profile requires irreversible 9/7,
/// two levels and its maintained input/resource bounds.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EncodeOptions {
    /// JP2 container or raw Part 1 codestream.
    pub format: OutputFormat,
    /// Requested packet progression; accepted orders depend on the encoder.
    pub progression_order: ProgressionOrder,
    /// Requested transform; lossless and target-rate have different admission.
    pub transform: WaveletTransform,
    /// Exact reversible coding or a bounded raw-codestream rate budget.
    pub quality: EncodeQuality,
    /// Number of wavelet levels, restricted by the selected profile.
    pub decomposition_levels: u8,
    /// Optional nominal tile dimensions; `None` selects a single image tile.
    pub tile_size: Option<TileSize>,
    /// Supplied records; accepted kinds and container combinations are restricted.
    pub metadata: Vec<MetadataRecord>,
}

impl EncodeOptions {
    /// Returns these options with `format` replaced.
    #[must_use]
    pub fn with_format(mut self, format: OutputFormat) -> Self {
        self.format = format;
        self
    }

    /// Returns these options with `progression_order` replaced.
    #[must_use]
    pub fn with_progression_order(mut self, progression_order: ProgressionOrder) -> Self {
        self.progression_order = progression_order;
        self
    }

    /// Returns these options with `transform` replaced.
    #[must_use]
    pub fn with_transform(mut self, transform: WaveletTransform) -> Self {
        self.transform = transform;
        self
    }

    /// Returns these options with `quality` replaced.
    #[must_use]
    pub fn with_quality(mut self, quality: EncodeQuality) -> Self {
        self.quality = quality;
        self
    }

    /// Returns these options with `decomposition_levels` replaced.
    #[must_use]
    pub fn with_decomposition_levels(mut self, decomposition_levels: u8) -> Self {
        self.decomposition_levels = decomposition_levels;
        self
    }

    /// Returns these options with `tile_size` replaced.
    #[must_use]
    pub fn with_tile_size(mut self, tile_size: Option<TileSize>) -> Self {
        self.tile_size = tile_size;
        self
    }

    /// Returns these options with `metadata` replaced.
    #[must_use]
    pub fn with_metadata(mut self, metadata: Vec<MetadataRecord>) -> Self {
        self.metadata = metadata;
        self
    }
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            format: OutputFormat::Jp2,
            progression_order: ProgressionOrder::Lrcp,
            transform: WaveletTransform::Reversible53,
            quality: EncodeQuality::Lossless,
            decomposition_levels: 0,
            tile_size: None,
            metadata: Vec::new(),
        }
    }
}

/// Encode parameters for lossless HTJ2K output.
///
/// [`encode_htj2k`] writes a raw codestream and [`encode_htj2k_jph`] writes
/// the same codestream bytes in a deterministic JPH container.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Htj2kEncodeOptions {
    /// Reversible 5/3 decomposition levels. The bounded algorithmic surface
    /// supports cleanup-only codestreams with zero or one level.
    pub decomposition_levels: u8,
}

/// Target rate for the bounded irreversible HTJ2K encoder.
///
/// Use [`encode_htj2k_lossy`] for raw output or [`encode_htj2k_lossy_jph`] for
/// JPH. This additive type leaves [`Htj2kEncodeOptions`] lossless and unchanged.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Htj2kLossyEncodeOptions {
    /// Complete raw-codestream bits per reference-grid pixel, excluding JPH.
    ///
    /// The exact finite positive `f32` is widened to `f64`, multiplied by the
    /// pixel count, then floored to whole bits and whole bytes. A successful
    /// stream never exceeds that budget and undershoots by at most
    /// `max(32 bytes, ceil(budget / 500))`. Invalid, zero, unrepresentable or
    /// unattainable budgets return an error; output is never padded or truncated.
    /// Search visits at most seventeen scalar candidates and is not exhaustive.
    pub bits_per_pixel: f32,
}

impl Htj2kEncodeOptions {
    /// Returns these options with `decomposition_levels` replaced.
    #[must_use]
    pub fn with_decomposition_levels(mut self, decomposition_levels: u8) -> Self {
        self.decomposition_levels = decomposition_levels;
        self
    }
}

impl Htj2kLossyEncodeOptions {
    /// Creates options for the given complete raw-codestream target rate.
    ///
    /// The rate is validated by the encoder, not by this constructor.
    #[must_use]
    pub fn new(bits_per_pixel: f32) -> Self {
        Self { bits_per_pixel }
    }
}

#[cfg(test)]
mod option_setter_tests {
    use super::*;

    #[test]
    fn lower_layer_limits_and_errors_build_without_literals() {
        let encode = codestream::LosslessEncodeLimits::default()
            .with_max_working_bytes(7)
            .with_max_output_bytes(9);
        assert_eq!((encode.max_working_bytes, encode.max_output_bytes), (7, 9));
        let index = Part1SourceIndexLimits::default()
            .with_header_bytes(1)
            .with_markers(2)
            .with_tile_parts(3);
        assert_eq!(
            (index.header_bytes, index.markers, index.tile_parts),
            (1, 2, 3)
        );
        let defaults = Part1SourceIndexLimits::default();
        assert_eq!(defaults.with_markers(5).header_bytes, defaults.header_bytes);
        let error = SourceError::new(SourceErrorKind::ShortRead, 4, 8, 2, "short");
        assert_eq!(
            (error.kind, error.offset, error.requested, error.available),
            (SourceErrorKind::ShortRead, 4, 8, 2)
        );
        assert_eq!(error.message, "short");
    }

    #[cfg(feature = "std")]
    fn execute_with(
        prepared: &PreparedPart1Decode<'_>,
        options: &Part1ExecutionOptions,
    ) -> (Vec<u8>, Part1DecodeWork) {
        let info = prepared.info();
        let mut samples = vec![0_u8; usize::try_from(info.width * info.height).unwrap()];
        let mut planes = [PlaneMut::new(
            &mut samples,
            info.width,
            info.height,
            usize::try_from(info.width).unwrap(),
            info.sample_format,
        )
        .unwrap()];
        let mut target = ImageViewMut::Planar {
            info,
            planes: &mut planes,
        };
        let work = execute_prepared_part1_decode(
            prepared,
            &mut target,
            &mut Part1DecodeWorkspace::new(),
            options,
        )
        .unwrap();
        (samples, work)
    }

    #[cfg(feature = "std")]
    #[test]
    fn prepared_execution_reports_work_only_when_requested() {
        let source = (0..17 * 13)
            .map(|index| (index * 37 % 251) as u8)
            .collect::<Vec<_>>();
        let raw = codestream::encode_planar_u8_no_decomp_test_fixture(17, 13, &[&source]).unwrap();
        let prepared = prepare_part1_decode(&raw, &PartialDecodeOptions::default()).unwrap();

        let (quiet_samples, quiet) = execute_with(&prepared, &Part1ExecutionOptions::default());
        assert_eq!(quiet, Part1DecodeWork::default());
        let (counted_samples, counted) = execute_with(
            &prepared,
            &Part1ExecutionOptions::default().with_collect_work_counters(true),
        );
        assert_eq!(counted_samples, quiet_samples);
        assert_eq!(counted_samples, source);
        assert!(counted.code_blocks_decoded > 0);
        assert!(counted.tier1_coefficients > 0);

        let mut reference_samples = vec![0_u8; quiet_samples.len()];
        let info = prepared.info();
        let mut planes =
            [PlaneMut::new(&mut reference_samples, 17, 13, 17, info.sample_format).unwrap()];
        let mut target = ImageViewMut::Planar {
            info,
            planes: &mut planes,
        };
        let timings = execute_prepared_part1_decode_into_with_workspace(
            &prepared,
            &mut target,
            &mut Part1DecodeWorkspace::new(),
            codestream::PreparedPart1ExecutionOptions {
                instrumentation: codestream::DecodeInstrumentation::WorkCounters,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reference_samples, counted_samples);
        assert_eq!(counted, Part1DecodeWork::from_stage_timings(&timings));
    }

    #[test]
    fn decode_limit_setters_replace_only_their_field() {
        let limits = DecodeLimits::default().with_max_output_samples(17);
        assert_eq!(
            limits,
            DecodeLimits {
                max_output_samples: 17,
            }
        );
        assert_eq!(
            DecodeLimits::default(),
            DecodeLimits {
                max_output_samples: DecodeLimits::BUILT_IN_MAX_OUTPUT_SAMPLES,
            }
        );
        assert_eq!(
            DecodeOptions::default().with_limits(limits),
            DecodeOptions {
                limits,
                ..DecodeOptions::default()
            }
        );
        assert_eq!(
            PartialDecodeOptions::default().with_limits(limits),
            PartialDecodeOptions {
                limits,
                ..PartialDecodeOptions::default()
            }
        );
        assert_eq!(
            InspectOptions::default().with_limits(limits),
            InspectOptions {
                limits,
                ..InspectOptions::default()
            }
        );
    }

    #[test]
    fn decode_and_inspect_setters_replace_only_their_field() {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_requested_components(ComponentSelection::Indices(vec![2, 0]))
            .with_max_quality_layers(Some(3))
            .with_target_layout(ComponentLayout::Interleaved)
            .with_allow_best_effort_backend_decode(true)
            .with_limits(DecodeLimits::default().with_max_output_samples(11));
        assert_eq!(
            options,
            DecodeOptions {
                allow_best_effort_backend_decode: true,
                mode: DecodeMode::Components,
                requested_components: ComponentSelection::Indices(vec![2, 0]),
                max_quality_layers: Some(3),
                target_layout: ComponentLayout::Interleaved,
                limits: DecodeLimits {
                    max_output_samples: 11,
                },
            }
        );
        assert_eq!(
            DecodeOptions::default().with_mode(DecodeMode::Components),
            DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            }
        );
        let inspect = InspectOptions::default()
            .with_preserve_raw_metadata(false)
            .with_classify_support(false)
            .with_limits(DecodeLimits::default().with_max_output_samples(13));
        assert_eq!(
            inspect,
            InspectOptions {
                preserve_raw_metadata: false,
                classify_support: false,
                limits: DecodeLimits {
                    max_output_samples: 13,
                },
            }
        );
    }

    #[test]
    fn partial_setters_replace_only_their_field() {
        let region = Region {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        };
        let tile = TileSelection {
            tile_x: 5,
            tile_y: 6,
        };
        let options = PartialDecodeOptions::default()
            .with_region(Some(region))
            .with_tile(Some(tile))
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 })
            .with_components(ComponentSelection::Indices(vec![1]))
            .with_max_quality_layers(Some(2))
            .with_target_layout(ComponentLayout::Interleaved)
            .with_limits(DecodeLimits::default().with_max_output_samples(13))
            .with_component_domain(ComponentDomain::Codestream);
        assert_eq!(
            options,
            PartialDecodeOptions {
                region: Some(region),
                tile: Some(tile),
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                components: ComponentSelection::Indices(vec![1]),
                max_quality_layers: Some(2),
                target_layout: ComponentLayout::Interleaved,
                limits: DecodeLimits {
                    max_output_samples: 13,
                },
                component_domain: ComponentDomain::Codestream,
            }
        );
        assert_eq!(
            PartialDecodeOptions::default().component_domain,
            ComponentDomain::Image
        );
        assert_eq!(
            PartialDecodeOptions::default().with_region(None),
            PartialDecodeOptions::default()
        );
    }

    #[test]
    fn encode_setters_and_constructors_replace_only_their_field() {
        let record = MetadataRecord {
            kind: MetadataKind::Xml,
            label: None,
            bytes: b"<a/>".to_vec(),
        };
        let tile_size = TileSize {
            width: 64,
            height: 32,
        };
        let options = EncodeOptions::default()
            .with_format(OutputFormat::J2kCodestream)
            .with_progression_order(ProgressionOrder::Rpcl)
            .with_transform(WaveletTransform::Irreversible97)
            .with_quality(EncodeQuality::TargetRate {
                bits_per_pixel: 1.5,
            })
            .with_decomposition_levels(2)
            .with_tile_size(Some(tile_size))
            .with_metadata(vec![record.clone()]);
        assert_eq!(
            options,
            EncodeOptions {
                format: OutputFormat::J2kCodestream,
                progression_order: ProgressionOrder::Rpcl,
                transform: WaveletTransform::Irreversible97,
                quality: EncodeQuality::TargetRate {
                    bits_per_pixel: 1.5,
                },
                decomposition_levels: 2,
                tile_size: Some(tile_size),
                metadata: vec![record],
            }
        );
        assert_eq!(
            Htj2kEncodeOptions::default().with_decomposition_levels(1),
            Htj2kEncodeOptions {
                decomposition_levels: 1,
            }
        );
        assert_eq!(
            Htj2kLossyEncodeOptions::new(0.75),
            Htj2kLossyEncodeOptions {
                bits_per_pixel: 0.75,
            }
        );
    }
}

/// Optional tile dimensions for the narrow native multi-tile encode surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileSize {
    /// Nominal tile width in reference-grid samples.
    pub width: u32,
    /// Nominal tile height in reference-grid samples.
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum EncodeQuality {
    /// Reversible coding with exact native component reconstruction.
    Lossless,
    /// Complete raw-codestream bits per reference-grid pixel.
    ///
    /// JP2 box overhead is excluded. The first supported lossy profile uses
    /// one tile, LRCP, one layer, irreversible 9/7, and two decomposition
    /// levels; unsupported or unattainable requests fail explicitly.
    TargetRate { bits_per_pixel: f32 },
}

/// Component selection shared by full and partial decode paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentSelection {
    /// Every source component, subject to profile admission.
    All,
    /// Non-empty, unique zero-based source indices. Output follows this order.
    Indices(Vec<u16>),
}

/// Scoped partial decode request. Unsupported combinations must fail explicitly.
///
/// Native HTJ2K admits several independently bounded partial-component shapes.
/// The lossy encoder route selects raw planar unsigned greyscale U16 component
/// zero. No-region requests admit one or two discarded levels; one contained
/// half-open region admits full, discard-one or discard-two output with each
/// endpoint independently ceiling-projected. Existing HTONLY branches retain
/// their documented component, discard and transform contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PartialDecodeOptions {
    /// Non-empty full-resolution image-relative half-open reference-grid
    /// rectangle. Mutually exclusive with [`Self::tile`]. Reduced lossy HT
    /// output independently ceiling-projects the rectangle's two endpoints on
    /// each axis and rejects an empty projection.
    pub region: Option<Region>,
    /// SIZ tile-grid coordinate resolved to the clipped image-relative tile
    /// rectangle. Mutually exclusive with [`Self::region`].
    pub tile: Option<TileSelection>,
    /// Full resolution or discarded finest levels within the selected profile.
    pub resolution: ResolutionLevel,
    /// Ordered native source selection, restricted by the selected profile.
    pub components: ComponentSelection,
    /// Maximum number of leading quality layers to reconstruct. Existing
    /// admitted one-layer profiles preserve their positive-limit behaviour.
    /// Among the profile routes, genuine truncation is bounded to the raw,
    /// full-image, planar, single-component two-layer LRCP profile; raw
    /// codestreams the general Part 1 admission accepts are truncated with any
    /// region, tile or reduction through the general path.
    pub max_quality_layers: Option<u16>,
    /// Requested storage layout; native unequal grids generally require planar.
    pub target_layout: ComponentLayout,
    /// Caller resource budgets, checked before decode work begins. Output
    /// samples count the requested window; a compatibility route that decodes
    /// the full image before cropping also checks that full decode.
    pub limits: DecodeLimits,
    /// Whether components are returned as reconstructed image components or as
    /// codestream components before the inverse multiple component
    /// transformation. See [`ComponentDomain`].
    pub component_domain: ComponentDomain,
}

/// Which side of the inverse multiple component transformation (ISO/IEC
/// 15444-1 Annex G) a partial component request observes.
///
/// The transformation couples codestream components zero to two only, so the
/// two domains coincide for every other component and for codestreams whose
/// coding style does not signal it. ISO/IEC 15444-4 B.2.3.1.2 compares Class 0
/// decoders on the first codestream component before the inverse transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ComponentDomain {
    /// Reconstructed image components, after any inverse component
    /// transformation.
    ///
    /// Several named profile routes keep returning the transformed codestream
    /// component zero, before the inverse transformation, for an explicit
    /// selection of component zero alone; their outputs are unchanged. Other
    /// selections and reductions that the general Part 1 path serves are
    /// returned in this domain.
    #[default]
    Image,
    /// Codestream components before the inverse component transformation.
    ///
    /// Where a tile signals the transformation, component zero is served by
    /// an admitted route that reconstructs it alone or by the general Part 1
    /// path; components one and two, whose transformed values can need one more
    /// bit than their signalled precision, are refused.
    Codestream,
}

impl PartialDecodeOptions {
    /// Returns these options with `region` replaced.
    #[must_use]
    pub fn with_region(mut self, region: Option<Region>) -> Self {
        self.region = region;
        self
    }

    /// Returns these options with `tile` replaced.
    #[must_use]
    pub fn with_tile(mut self, tile: Option<TileSelection>) -> Self {
        self.tile = tile;
        self
    }

    /// Returns these options with `resolution` replaced.
    #[must_use]
    pub fn with_resolution(mut self, resolution: ResolutionLevel) -> Self {
        self.resolution = resolution;
        self
    }

    /// Returns these options with `components` replaced.
    #[must_use]
    pub fn with_components(mut self, components: ComponentSelection) -> Self {
        self.components = components;
        self
    }

    /// Returns these options with `max_quality_layers` replaced.
    #[must_use]
    pub fn with_max_quality_layers(mut self, max_quality_layers: Option<u16>) -> Self {
        self.max_quality_layers = max_quality_layers;
        self
    }

    /// Returns these options with `target_layout` replaced.
    #[must_use]
    pub fn with_target_layout(mut self, target_layout: ComponentLayout) -> Self {
        self.target_layout = target_layout;
        self
    }

    /// Returns these options with `limits` replaced.
    #[must_use]
    pub fn with_limits(mut self, limits: DecodeLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Returns these options with `component_domain` replaced.
    #[must_use]
    pub fn with_component_domain(mut self, component_domain: ComponentDomain) -> Self {
        self.component_domain = component_domain;
        self
    }
}

impl Default for PartialDecodeOptions {
    fn default() -> Self {
        Self {
            region: None,
            tile: None,
            resolution: ResolutionLevel::Full,
            components: ComponentSelection::All,
            max_quality_layers: None,
            target_layout: ComponentLayout::Planar,
            limits: DecodeLimits::default(),
            component_domain: ComponentDomain::Image,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Image-relative half-open rectangle expressed as origin plus extent.
pub struct Region {
    /// Horizontal origin relative to the full-resolution image.
    pub x: u32,
    /// Vertical origin relative to the full-resolution image.
    pub y: u32,
    /// Positive half-open horizontal extent.
    pub width: u32,
    /// Positive half-open vertical extent.
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Zero-based horizontal and vertical coordinates in the SIZ tile grid.
pub struct TileSelection {
    /// Zero-based horizontal SIZ tile-grid coordinate.
    pub tile_x: u32,
    /// Zero-based vertical SIZ tile-grid coordinate.
    pub tile_y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionLevel {
    /// Reconstruct the full-resolution grid.
    Full,
    /// Discard this many finest levels; exact geometry/admission is route-specific.
    Reduced { discard_levels: u8 },
}

/// Internal/test-oriented descriptor for partial-decode work planning.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartialDecodeWorkPlan {
    pub request: PartialDecodeOptions,
    pub selected_resolution: PlannedResolution,
    pub full_image_full_resolution_fallback: bool,
    pub selected_tiles: Vec<PlannedPartialTile>,
    pub selected_components: Vec<u16>,
    pub work_units: PlannedPartialWorkUnits,
    pub evidence: PartialDecodePlanEvidence,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlannedResolution {
    pub discard_levels: u8,
    pub codestream_resolution_level: Option<u8>,
    pub width: u32,
    pub height: u32,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlannedPartialTile {
    pub tile_index: u16,
    pub tile_x: u32,
    pub tile_y: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlannedPartialWorkUnits {
    pub packet_detail: WorkUnitDetail,
    pub code_block_detail: WorkUnitDetail,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkUnitDetail {
    NotAvailableYet { status: &'static str },
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartialDecodePlanEvidence {
    TrueCodestreamPartialCandidate,
    FullDecodeBackedAdapter,
}

impl PartialDecodeWorkPlan {
    #[allow(dead_code)]
    pub(crate) fn satisfies_true_partial_assertions(&self) -> bool {
        self.evidence == PartialDecodePlanEvidence::TrueCodestreamPartialCandidate
            && !self.full_image_full_resolution_fallback
            && (self.selected_resolution.discard_levels > 0
                || self.request.region.is_some()
                || self.request.tile.is_some()
                || !matches!(self.request.components, ComponentSelection::All))
    }
}

/// Contiguous-prefix input feeder for callers that receive bytes over time.
///
/// This deliberately buffers a growing byte slice and reuses the normal inspect
/// and decode paths. It is not a packet index, byte-range cache, or arbitrary
/// random-access streaming contract.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncrementalDecoder {
    buffer: Vec<u8>,
}

impl IncrementalDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append the next contiguous bytes for this image.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    pub fn buffered_bytes(&self) -> &[u8] {
        &self.buffer
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Try metadata inspection against the bytes fed so far.
    pub fn inspect(&self, options: &InspectOptions) -> Result<Metadata> {
        inspect(&self.buffer, options)
    }

    /// Decode only when the buffered bytes already contain a complete input.
    pub fn decode(&self, options: &DecodeOptions) -> Result<Image> {
        decode(&self.buffer, options)
    }

    /// Run the conservative partial-decode prototype against buffered bytes.
    pub fn decode_partial(&self, options: &PartialDecodeOptions) -> Result<Image> {
        decode_partial(&self.buffer, options)
    }
}

/// Inspect container and codestream metadata without allocating image samples.
///
/// Empty input is a structured error; inspection does not invent image metadata.
///
/// ```
/// use emuella_j2k_core::{inspect, InspectOptions, J2kError};
/// assert!(matches!(inspect(&[], &InspectOptions::default()),
///     Err(J2kError::TruncatedInput { needed: 1, remaining: 0 })));
/// ```
pub fn inspect(input: &[u8], options: &InspectOptions) -> Result<Metadata> {
    inspect_with_general_part1(input, options).map(|(metadata, _)| metadata)
}

/// [`inspect`], also returning what support classification learned about the
/// general Part 1 admission, so that a decode admits a codestream once.
fn inspect_with_general_part1(
    input: &[u8],
    options: &InspectOptions,
) -> Result<(Metadata, GeneralPart1Inspection)> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    let maximum = options.limits.lowered_max_output_samples()?;
    let (metadata, general) = inspect_metadata(input, options)?;
    if let Some(maximum) = maximum {
        // The smallest full decode: every component at full resolution on its
        // own sampled grid. Rendered output can need more; decode checks that.
        let requested = requested_output_samples(
            input,
            &metadata,
            OutputSampleMeasure::Native(&ComponentSelection::All),
            None,
            None,
            0,
        )?;
        check_output_sample_limit(requested, maximum)?;
    }
    Ok((metadata, general))
}

fn inspect_metadata(
    input: &[u8],
    options: &InspectOptions,
) -> Result<(Metadata, GeneralPart1Inspection)> {
    if input.starts_with(&[0xff, 0x4f]) {
        let codestream = codestream::parse(input).map_err(map_codestream_error)?;
        #[cfg(feature = "std")]
        codestream::validate_part15_packet_signalling(input, &codestream)
            .map_err(map_codestream_error)?;
        return Ok(metadata_from_codestream(input, codestream, options));
    }

    let container = container::parse(input).map_err(map_container_error)?;
    metadata_from_container(input, container, options)
}

/// What support classification learned about the general Part 1 admission
/// of a raw codestream, or of a JP2 file's codestream that only the general
/// presentation renders.
enum GeneralPart1Inspection {
    /// Classification ended before the general admission, or did not need
    /// it.
    NotAttempted,
    /// The general admission refused the codestream.
    Refused,
    /// The general admission accepted the codestream; its parse and
    /// admission are kept for the decode.
    Admitted(Box<(codestream::Codestream, codestream::GeneralPart1Admission)>),
    /// The general admission accepted a JP2 file's codestream, but the
    /// general presentation does not render the file. Component requests
    /// still decode it; support classification is unchanged.
    Unpresentable(Box<(codestream::Codestream, codestream::GeneralPart1Admission)>),
}

impl GeneralPart1Inspection {
    /// The admitted codestream and its admission, admitting `codestream_bytes`
    /// here only when inspection did not.
    fn into_admitted(
        self,
        codestream_bytes: &[u8],
    ) -> Result<Option<(codestream::Codestream, codestream::GeneralPart1Admission)>> {
        match self {
            Self::Admitted(admitted) | Self::Unpresentable(admitted) => Ok(Some(*admitted)),
            Self::Refused => Ok(None),
            Self::NotAttempted => {
                let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
                Ok(admit_general_part1_codestream(codestream_bytes, &parsed)
                    .map(|admission| (parsed, admission)))
            }
        }
    }

    /// Whether the general admission accepts the codestream, admitting
    /// `codestream_bytes` here only when inspection did not.
    fn admits(&self, codestream_bytes: &[u8]) -> Result<bool> {
        match self {
            Self::Admitted(_) | Self::Unpresentable(_) => Ok(true),
            Self::Refused => Ok(false),
            Self::NotAttempted => {
                let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
                Ok(admit_general_part1_codestream(codestream_bytes, &parsed).is_some())
            }
        }
    }
}

#[cfg(all(test, feature = "std"))]
std::thread_local! {
    /// General Part 1 admissions resolved on this thread, so that tests can
    /// check that one request admits a codestream at most once.
    static GENERAL_PART1_ADMISSIONS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The complete general Part 1 admission of `parsed`, or `None` when the
/// general path refuses it. Every admission that a decode, discovery or
/// caller-owned request resolves for the general path goes through here, so
/// that tests can count them. The compatibility crop route's refusal of
/// general-only inputs ([`refuse_general_only_partial`]) asks
/// `codestream::is_general_part1_codestream` instead, without keeping an
/// admission.
fn admit_general_part1_codestream(
    input: &[u8],
    parsed: &codestream::Codestream,
) -> Option<codestream::GeneralPart1Admission> {
    #[cfg(all(test, feature = "std"))]
    GENERAL_PART1_ADMISSIONS.with(|count| count.set(count.get() + 1));
    codestream::plan_general_part1_codestream(input, parsed).ok()
}

/// How a request's output samples are counted against [`DecodeLimits`].
#[derive(Clone, Copy)]
enum OutputSampleMeasure<'a> {
    /// Selected native component planes, each on its own sampled grid.
    Native(&'a ComponentSelection),
    /// Rendered channels on the reference grid: the presentation's channel
    /// count, but never fewer than the codestream's component count.
    Rendered { channels: u16 },
}

/// Reject a full decode request whose output exceeds a lowered caller budget.
///
/// This reads headers only. It runs before any route prepares packet state or
/// allocates output, and is a no-op for the default (built-in) budget.
/// `metadata` is the default inspection of `input`.
fn enforce_decode_limits(input: &[u8], metadata: &Metadata, options: &DecodeOptions) -> Result<()> {
    let Some(maximum) = options.limits.lowered_max_output_samples()? else {
        return Ok(());
    };
    let measure = match options.mode {
        DecodeMode::Components => OutputSampleMeasure::Native(&options.requested_components),
        DecodeMode::Rendered => match jp2_presentation::for_request(input, metadata, options) {
            Ok(plan) => OutputSampleMeasure::Rendered {
                channels: plan.map_or(0, |plan| {
                    plan.shape(options.target_layout).output_components
                }),
            },
            // The established routes refuse such a request again, and the
            // general presentation, when it serves it, checks its own
            // output against the limit.
            Err(J2kError::Unsupported { .. }) => return Ok(()),
            Err(error) => return Err(error),
        },
    };
    let requested = requested_output_samples(input, metadata, measure, None, None, 0)?;
    check_output_sample_limit(requested, maximum)
}

/// Partial counterpart of [`enforce_decode_limits`]: count the requested
/// region or tile at the requested resolution.
fn enforce_partial_decode_limits(
    input: &[u8],
    options: &PartialDecodeOptions,
    mode: DecodeMode,
) -> Result<()> {
    let Some(maximum) = options.limits.lowered_max_output_samples()? else {
        return Ok(());
    };
    let metadata = inspect(input, &InspectOptions::default())?;
    let measure = match mode {
        DecodeMode::Components => OutputSampleMeasure::Native(&options.components),
        DecodeMode::Rendered => OutputSampleMeasure::Rendered { channels: 0 },
    };
    let discard_levels = match options.resolution {
        ResolutionLevel::Full => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    let requested = requested_output_samples(
        input,
        &metadata,
        measure,
        options.region,
        options.tile,
        discard_levels,
    )?;
    check_output_sample_limit(requested, maximum)
}

fn check_output_sample_limit(requested: Option<u64>, maximum: u64) -> Result<()> {
    match requested {
        Some(requested) if requested > maximum => Err(J2kError::LimitExceeded {
            limit: "max_output_samples",
            requested,
            maximum,
        }),
        _ => Ok(()),
    }
}

/// Primary codestream of any inspected format, or `None` when there is none.
fn primary_codestream_bytes<'a>(input: &'a [u8], metadata: &Metadata) -> Result<Option<&'a [u8]>> {
    match metadata.format {
        InputFormat::J2kCodestream | InputFormat::Htj2kCodestream => Ok(Some(input)),
        InputFormat::Jp2 | InputFormat::Jph => {
            let container = container::parse(input).map_err(map_container_error)?;
            container
                .primary_codestream(input)
                .map_err(map_container_error)
        }
        InputFormat::Unknown => Ok(None),
    }
}

/// Count a request's output samples from SIZ geometry alone, saturating at
/// `u64::MAX`. Returns `None` when no codestream exists, so no route can decode.
///
/// Each image-relative window maps to the absolute reference grid, then to a
/// component grid by ceiling division by its separations, then to the reduced
/// grid by ceiling division by `2^discard_levels`, as the decode routes do.
/// A window outside the image is counted unclipped and an out-of-range
/// component is skipped: their routes reject them, and over-counting a
/// rejected request is harmless. A region takes precedence over a tile for
/// the same reason.
fn requested_output_samples(
    input: &[u8],
    metadata: &Metadata,
    measure: OutputSampleMeasure<'_>,
    region: Option<Region>,
    tile: Option<TileSelection>,
    discard_levels: u8,
) -> Result<Option<u64>> {
    let Some(codestream_bytes) = primary_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let siz = &parsed.siz;
    let window = match (region, tile) {
        (Some(region), _) => region,
        (None, Some(tile)) => direct_part1_tile_region(siz, tile)?,
        (None, None) => Region {
            x: 0,
            y: 0,
            width: parsed.image_width(),
            height: parsed.image_height(),
        },
    };
    // Each coordinate is below 2^34, so these sums cannot overflow.
    let x0 = u64::from(siz.image_origin_x) + u64::from(window.x);
    let y0 = u64::from(siz.image_origin_y) + u64::from(window.y);
    let x1 = x0 + u64::from(window.width);
    let y1 = y0 + u64::from(window.height);
    let reduce = |coordinate: u64| {
        if discard_levels >= 63 {
            u64::from(coordinate != 0)
        } else {
            coordinate.div_ceil(1 << discard_levels)
        }
    };
    let plane_samples = |horizontal_separation: u8, vertical_separation: u8| {
        // SIZ parsing rejects zero separations; `max` keeps division defined.
        let x_step = u64::from(horizontal_separation.max(1));
        let y_step = u64::from(vertical_separation.max(1));
        let width = reduce(x1.div_ceil(x_step)).saturating_sub(reduce(x0.div_ceil(x_step)));
        let height = reduce(y1.div_ceil(y_step)).saturating_sub(reduce(y0.div_ceil(y_step)));
        width.saturating_mul(height)
    };
    let component_samples = |component: &codestream::ComponentParameters| {
        plane_samples(
            component.horizontal_separation,
            component.vertical_separation,
        )
    };
    let total = match measure {
        OutputSampleMeasure::Native(ComponentSelection::All) => siz
            .components
            .iter()
            .map(component_samples)
            .fold(0_u64, u64::saturating_add),
        OutputSampleMeasure::Native(ComponentSelection::Indices(indices)) => indices
            .iter()
            .filter_map(|index| siz.components.get(usize::from(*index)))
            .map(component_samples)
            .fold(0_u64, u64::saturating_add),
        OutputSampleMeasure::Rendered { channels } => {
            plane_samples(1, 1).saturating_mul(u64::from(channels.max(siz.component_count())))
        }
    };
    Ok(Some(total))
}

mod native_diagnostics;
pub use native_diagnostics::{
    DecodeRoute, NativeDecodeTimings, NativePackingRoute, decode_partial_with_route,
    decode_with_route,
};
#[cfg(feature = "std")]
pub use native_diagnostics::{component_domains_differ, decode_native_d2_profiled};

/// Convenience full decode that owns the returned image buffers.
///
/// The default request is rendered, planar and all-component. Use
/// [`DecodeMode::Components`] for native meaning. [`Image::component_info`]
/// describes actual native grids; [`Image::info`] can retain reference dimensions.
///
/// The bounded mapped JP2 route resolves palette, channel order and straight
/// alpha after independent native reconstruction. Rendered descriptors carry
/// no source component index; RGBA preserves colour samples beneath zero alpha.
/// Bounded two-level irreversible HT supports full native component output in
/// raw codestreams and JPH; it does not enable rendered projection.
///
/// # Errors
/// Returns structured [`J2kError`] for invalid/truncated input, invalid options,
/// unsupported input/request combinations or reconstruction failures. A prior
/// inspection or successful [`decode_shape`] does not prove sample decode.
pub fn decode(input: &[u8], options: &DecodeOptions) -> Result<Image> {
    decode_impl(input, options, None)
}

fn decode_impl(
    input: &[u8],
    options: &DecodeOptions,
    timings: Option<&mut NativeDecodeTimings>,
) -> Result<Image> {
    decode_impl_routed(input, options, timings).map(|(image, _)| image)
}

/// Full decode that also names the route in the established order that
/// produced the image. The order and every route's admission are those of
/// [`decode`]; the name is only reported.
fn decode_impl_routed(
    input: &[u8],
    options: &DecodeOptions,
    timings: Option<&mut NativeDecodeTimings>,
) -> Result<(Image, DecodeRoute)> {
    decode_impl_routed_with(input, options, timings, GeneralPresentation::Fallback)
}

/// Whether a rendered request that every established route refuses falls
/// back to the general presentation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GeneralPresentation {
    Fallback,
    /// Only the established routes serve the request, and the general
    /// Part 1 component path serves raw codestreams only. The partial
    /// compatibility route, which crops a whole-image decode, uses this so
    /// that the general Part 1 partial path keeps the requests it served and
    /// JP2 partial requests keep their established refusals.
    Excluded,
}

fn decode_impl_routed_with(
    input: &[u8],
    options: &DecodeOptions,
    timings: Option<&mut NativeDecodeTimings>,
    presentation: GeneralPresentation,
) -> Result<(Image, DecodeRoute)> {
    #[cfg(feature = "std")]
    let start = timings.as_ref().map(|_| std::time::Instant::now());
    let (metadata, mut general) = inspect_full_decode_request(input, options)?;
    // Only rendered requests that every established route refuses as
    // unsupported reach the general presentation, so a request served
    // before keeps its route and output.
    #[cfg(not(feature = "std"))]
    let start = ();
    if presentation == GeneralPresentation::Excluded
        && metadata.format == InputFormat::Jp2
        && general_part1_serves_full_decode(input, &metadata, options, &general)?
    {
        // The refusal that ends the established routes.
        require_supported_metadata(&metadata)?;
        return Err(native_decode_unsupported(&metadata, options));
    }
    match decode_established_routes(input, &metadata, options, &mut general, timings, start) {
        Err(refusal)
            if presentation == GeneralPresentation::Fallback
                && general_presentation_fallback(&refusal, options) =>
        {
            match general_presentation::for_request(input, &metadata, options, general)? {
                Some(plan) => plan
                    .decode(options)
                    .map(|image| (image, DecodeRoute::GeneralPart1)),
                None => Err(refusal),
            }
        }
        result => result,
    }
}

/// Validate a full decode request and inspect its input once: the checks
/// that [`decode`], [`decode_shape`], [`decode_component_info`] and
/// [`decode_into`] share before choosing a route. The inspection keeps what
/// support classification learned about the general Part 1 admission, so
/// that the request admits a codestream at most once.
fn inspect_full_decode_request(
    input: &[u8],
    options: &DecodeOptions,
) -> Result<(Metadata, GeneralPart1Inspection)> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }

    if !matches!(options.requested_components, ComponentSelection::All)
        && options.mode != DecodeMode::Components
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "component-subset full decode is available only in component mode",
        ));
    }
    validate_max_quality_layers(options.mode, options.max_quality_layers)?;

    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    validate_max_quality_layer_profile(input, &metadata, options)?;
    validate_requested_components(input, &metadata, options)?;
    if options.allow_best_effort_backend_decode {
        validate_native_best_effort_decode_request(&metadata)?;
    }
    enforce_decode_limits(input, &metadata, options)?;
    Ok((metadata, general))
}

/// Whether a refusal of the established routes leaves a rendered request to
/// the general presentation.
fn general_presentation_fallback(refusal: &J2kError, options: &DecodeOptions) -> bool {
    options.mode == DecodeMode::Rendered && matches!(refusal, J2kError::Unsupported { .. })
}

/// When a timed decode started, for its preparation timing.
#[cfg(feature = "std")]
type DecodeStart = Option<std::time::Instant>;
#[cfg(not(feature = "std"))]
type DecodeStart = ();

/// The established full-decode routes, in order, ending with the general
/// Part 1 component path.
#[cfg_attr(not(feature = "std"), allow(unused_mut, unused_variables))]
fn decode_established_routes(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &mut GeneralPart1Inspection,
    mut timings: Option<&mut NativeDecodeTimings>,
    start: DecodeStart,
) -> Result<(Image, DecodeRoute)> {
    if let Some(plan) = jp2_presentation::for_request(input, metadata, options)? {
        return plan
            .decode(options)
            .map(|image| (image, DecodeRoute::Jp2Presentation));
    }
    reject_unsupported_rendered_projection(input, metadata, options)?;
    reject_unsupported_part1_rendered_sampling(input, metadata, options)?;
    if let Some(image) = decode_bounded_jp2_high_precision_greyscale(input, metadata, options)? {
        return Ok((image, DecodeRoute::Jp2HighPrecisionGreyscale));
    }
    if let Some(image) = decode_bounded_jp2_sycc_420(input, metadata, options)? {
        return Ok((image, DecodeRoute::Jp2Sycc420));
    }
    #[cfg(feature = "std")]
    if let Some(image) = decode_algorithmic_htj2k(input, metadata, options, general)? {
        return Ok((image, DecodeRoute::AlgorithmicHtj2k));
    }
    if let Some(image) =
        decode_owned_part1_p0_13_high_component_progression(input, metadata, options)?
    {
        return Ok((image, DecodeRoute::Part1P0_13HighComponentProgression));
    }
    if let Some(image) =
        decode_owned_part1_p0_10_subsampled_reversible_mct(input, metadata, options)?
    {
        return Ok((image, DecodeRoute::Part1P0_10SubsampledReversibleMct));
    }
    #[cfg(feature = "std")]
    if let (Some(timings), Some(start)) = (timings.as_deref_mut(), start) {
        timings.core_preparation_ns = start.elapsed().as_nanos();
    }
    if let Some(image) = decode_owned_baseline(input, metadata, options, timings)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_general_part1(input, metadata, options, general)? {
        return Ok((image, DecodeRoute::GeneralPart1));
    }

    require_supported_metadata(metadata)?;
    Err(native_decode_unsupported(metadata, options))
}

/// Decode a raw Part 1 codestream, or a JP2 file's Part 1 codestream, that
/// every profile-scoped route refused but the general Part 1 admission
/// accepts.
///
/// The general path produces native component samples here; rendered
/// requests that every established route refuses reach
/// [`general_presentation`] instead.
fn decode_general_part1(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &mut GeneralPart1Inspection,
) -> Result<Option<Image>> {
    if options.mode != DecodeMode::Components {
        return Ok(None);
    }
    let Some(codestream_bytes) = general_part1_codestream(input, metadata, general)? else {
        return Ok(None);
    };
    // Inspection, which every decode runs first, usually resolved the
    // admission already; the decode then reuses its parse and admission.
    let general = core::mem::replace(general, GeneralPart1Inspection::NotAttempted);
    let Some((parsed, admission)) = general.into_admitted(codestream_bytes)? else {
        return Ok(None);
    };
    let indices =
        requested_codestream_component_indices(input, metadata, &options.requested_components)?;
    let decoded = codestream::decode_general_part1_planned(
        codestream_bytes,
        &parsed,
        &admission,
        Some(&indices),
        options.max_quality_layers,
    )
    .map_err(map_codestream_error)?;
    let component_info =
        part1_component_info(codestream_bytes, &options.requested_components, None)?;
    decoded_baseline_to_image_with_component_info_impl(decoded, options, Some(component_info), None)
        .map(Some)
}

fn general_part1_component_decode_is_available(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<bool> {
    if options.mode != DecodeMode::Components {
        return Ok(false);
    }
    match general_part1_codestream(input, metadata, general)? {
        Some(codestream_bytes) => general.admits(codestream_bytes),
        None => Ok(false),
    }
}

/// Whether the full decode of a component request reaches the general Part 1
/// path: the general admission accepts its codestream and every established
/// route before it in [`decode_established_routes`] declines it. Callers
/// that act on this check the route the decode reports.
fn general_part1_serves_full_decode(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<bool> {
    if !general_part1_component_decode_is_available(input, metadata, options, general)? {
        return Ok(false);
    }
    #[cfg(feature = "std")]
    if ht_high_component::shape(input, metadata, options)?.is_some() {
        return Ok(false);
    }
    if p0_13_high_component_progression_decode_shape(input, metadata, options)?.is_some()
        || p0_10_subsampled_reversible_mct_decode_shape(input, metadata, options)?.is_some()
    {
        return Ok(false);
    }
    Ok(!native_full_decode_is_available(input, metadata)?
        || owned_baseline_refuses_component_request(input, metadata, options)?)
}

/// Whether [`decode_owned_baseline`] admits a component request's codestream
/// but refuses the request itself at header validation, as for multi-tile or
/// three-component 9-7 codestreams outside its single-tile profile, so the
/// full decode falls through to the general Part 1 path.
fn owned_baseline_refuses_component_request(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<bool> {
    if options.mode != DecodeMode::Components {
        return Ok(false);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(false);
    };
    if !codestream::is_owned_baseline_profile(codestream_bytes) {
        return Ok(false);
    }
    let layer_indices;
    let selection = if options.max_quality_layers.is_some() {
        layer_indices = requested_component_indices(metadata, &options.requested_components)?;
        Some(layer_indices.as_slice())
    } else {
        match &options.requested_components {
            ComponentSelection::All => None,
            ComponentSelection::Indices(indices) => Some(indices.as_slice()),
        }
    };
    Ok(codestream::owned_baseline_component_request_is_refused(
        codestream_bytes,
        selection,
        options.max_quality_layers,
    ))
}

/// The codestream that the general Part 1 component path decodes for
/// `metadata`'s input: the input itself when [`general_part1_serves_format`]
/// holds, or the primary Part 1 codestream of a JP2 file. Partial requests
/// for JP2 files stay on their established routes.
fn general_part1_codestream<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    general: &GeneralPart1Inspection,
) -> Result<Option<&'a [u8]>> {
    if general_part1_serves_format(metadata, general) {
        return Ok(Some(input));
    }
    if metadata.format == InputFormat::Jp2
        && metadata
            .codestream
            .as_ref()
            .is_some_and(|codestream| codestream.kind == CodestreamKind::J2k)
    {
        return primary_part1_codestream_bytes(input, metadata);
    }
    Ok(None)
}

/// The codestream of a request that the general Part 1 component path
/// serves; callers check that it serves the request first.
fn served_general_part1_codestream<'a>(
    input: &'a [u8],
    metadata: &Metadata,
    general: &GeneralPart1Inspection,
) -> Result<&'a [u8]> {
    general_part1_codestream(input, metadata, general)?.ok_or_else(|| J2kError::InternalInvariant {
        message: "the general Part 1 path serves a request without a codestream".into(),
    })
}

/// Whether the general Part 1 path may serve `metadata`'s input as a raw
/// codestream: any raw Part 1 codestream, and a raw HTJ2K codestream only
/// when support classification admitted it after every native HTJ2K route
/// refused it.
fn general_part1_serves_format(metadata: &Metadata, general: &GeneralPart1Inspection) -> bool {
    metadata.format == InputFormat::J2kCodestream || general_part1_admitted_htj2k(metadata, general)
}

/// Whether support classification handed a raw HTJ2K codestream to the
/// general Part 1 path.
fn general_part1_admitted_htj2k(metadata: &Metadata, general: &GeneralPart1Inspection) -> bool {
    metadata.format == InputFormat::Htj2kCodestream
        && matches!(general, GeneralPart1Inspection::Admitted(_))
}

/// Decode the supported algorithmic HTJ2K profile with caller-retained block
/// workspace.
///
/// Returns `Ok(None)` for non-HTJ2K input or HTJ2K outside the admitted
/// lossless profiles or the bounded two-level irreversible native profile.
/// The latter requires all components in component mode, for raw HT and JPH.
#[cfg(feature = "std")]
pub fn decode_htj2k_with_workspace(
    input: &[u8],
    options: &DecodeOptions,
    workspace: &mut Htj2kDecodeWorkspace,
) -> Result<Option<Image>> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    enforce_decode_limits(input, &metadata, options)?;
    let native_component_grid =
        validate_htj2k_native_component_grid_request(input, &metadata, options)?;
    if let Some(image) = ht_high_component::decode(input, options, workspace)? {
        return Ok(Some(image));
    }
    if native_component_grid.is_none()
        && !matches!(options.requested_components, ComponentSelection::All)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "component-subset full decode is not enabled for this HTJ2K profile",
        ));
    }
    validate_max_quality_layers(options.mode, options.max_quality_layers)?;
    validate_max_quality_layer_profile(input, &metadata, options)?;
    reject_unsupported_rendered_projection(input, &metadata, options)?;
    decode_algorithmic_htj2k_with_workspace(input, &metadata, options, &general, workspace)
}

/// Run the real HTJ2K cleanup-output prefix parser for an admitted algorithmic
/// HTJ2K profile using caller-retained workspace.
///
/// Returns `Ok(None)` when the input is outside that profile. This is diagnostic
/// instrumentation for implementation and benchmark work, not a full-image
/// decode path.
#[doc(hidden)]
#[cfg(feature = "std")]
pub fn decode_htj2k_cleanup_vlc_output_probe_with_workspace(
    input: &[u8],
    options: &DecodeOptions,
    workspace: &mut Htj2kDecodeWorkspace,
) -> Result<Option<Htj2kCleanupVlcOutputProbe>> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }

    if !matches!(options.requested_components, ComponentSelection::All) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "component-subset HTJ2K cleanup probing is not implemented",
        ));
    }

    let metadata = inspect(input, &InspectOptions::default())?;
    validate_max_quality_layers(options.mode, options.max_quality_layers)?;
    validate_max_quality_layer_profile(input, &metadata, options)?;
    if options.allow_best_effort_backend_decode {
        validate_native_best_effort_decode_request(&metadata)?;
    }
    enforce_decode_limits(input, &metadata, options)?;
    reject_unsupported_rendered_projection(input, &metadata, options)?;
    decode_htj2k_cleanup_vlc_output_probe_from_metadata(input, &metadata, workspace)
}

/// Resolve the full-image output shape for a decode request without allocating
/// image samples. For mapped JP2 this reports the resolved rendered channel
/// count (including alpha), not merely the native component count. Packet and
/// palette-index sample failures can still occur during decode.
/// For unequal native grids, this remains a reference-image description;
/// consult component descriptors and the selected profile before sizing planes.
///
/// # Errors
/// Invalid/truncated structure, invalid options and unsupported request profiles
/// return [`J2kError`]. Discovery success is not a pixel-reconstruction pass.
pub fn decode_shape(input: &[u8], options: &DecodeOptions) -> Result<DecodeShape> {
    decode_shape_routed(input, options).map(|(shape, _)| shape)
}

/// Resolve the native plane descriptors of a planar component-mode full
/// decode request without decoding samples.
///
/// The descriptors are the [`Image::component_info`] that [`decode`] returns
/// for the same request: one per selected component, in output order, each
/// with its own dimensions, origin, sampling separations and sample format.
/// They are resolved where planes can differ from one another: requests
/// served by the general Part 1 path, whose selected components may differ
/// in precision, signedness and sampling, and native HTJ2K component grids.
/// Size each plane of a planar [`decode_into`] target from its own
/// descriptor. [`decode_shape`] still describes the reference image.
///
/// # Errors
/// Requests that [`decode_shape`] refuses keep their errors. Rendered or
/// interleaved requests, and component requests that another profile serves,
/// return [`J2kError::Unsupported`] with
/// [`UnsupportedFeature::ComponentLayout`]: their caller-owned planes share the
/// dimensions and sample format that [`decode_shape`] reports.
pub fn decode_component_info(input: &[u8], options: &DecodeOptions) -> Result<Vec<ComponentInfo>> {
    let (metadata, general) = inspect_full_decode_request(input, options)?;
    if options.mode != DecodeMode::Components || options.target_layout != ComponentLayout::Planar {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "native component descriptors require planar component output",
        ));
    }
    established_decode_shape(input, &metadata, options, &general)?;
    if let Some(component_info) =
        validate_htj2k_native_component_grid_request(input, &metadata, options)?
    {
        return Ok(component_info);
    }
    if general_part1_serves_full_decode(input, &metadata, options, &general)? {
        let codestream_bytes = served_general_part1_codestream(input, &metadata, &general)?;
        return part1_component_info(codestream_bytes, &options.requested_components, None);
    }
    Err(unsupported(
        UnsupportedFeature::ComponentLayout,
        "native component descriptors are resolved for the general Part 1 path and native HTJ2K component grids; other planes follow decode_shape",
    ))
}

/// [`decode_shape`], also reporting whether the general presentation serves
/// the request with output channels that differ in sample format.
fn decode_shape_routed(input: &[u8], options: &DecodeOptions) -> Result<(DecodeShape, bool)> {
    let (metadata, general) = inspect_full_decode_request(input, options)?;
    // The same fallback as the full decode.
    match established_decode_shape(input, &metadata, options, &general) {
        Err(refusal) if general_presentation_fallback(&refusal, options) => {
            match general_presentation::for_request(input, &metadata, options, general)? {
                Some(plan) => Ok((plan.shape(options.target_layout), plan.has_mixed_formats())),
                None => Err(refusal),
            }
        }
        result => result.map(|shape| (shape, false)),
    }
}

/// The shape on the established full-decode routes, in decode order.
fn established_decode_shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<DecodeShape> {
    let metadata = metadata.clone();
    if let Some(plan) = jp2_presentation::for_request(input, &metadata, options)? {
        return Ok(plan.shape(options.target_layout));
    }
    reject_unsupported_rendered_projection(input, &metadata, options)?;
    reject_unsupported_part1_rendered_sampling(input, &metadata, options)?;

    if options.mode == DecodeMode::Rendered
        && is_bounded_jp2_high_precision_greyscale_input(input, &metadata)?
    {
        return decode_shape_from_metadata(&metadata, options);
    }

    if options.mode == DecodeMode::Rendered && is_bounded_jp2_sycc_420_input(input, &metadata)? {
        let image = metadata.image.as_ref().ok_or_else(sample_size_overflow)?;
        return Ok(DecodeShape {
            width: image.width,
            height: image.height,
            codestream_components: 3,
            colour_channels: 3,
            output_components: 3,
            sample_format: SampleFormat::U8,
            layout: options.target_layout,
            byte_order: None,
            color_model: ColorModel::Rgb,
            mode: DecodeMode::Rendered,
        });
    }

    #[cfg(feature = "std")]
    if let Some(shape) = ht_high_component::shape(input, &metadata, options)? {
        return Ok(shape);
    }
    if let Some(shape) = p0_13_high_component_progression_decode_shape(input, &metadata, options)? {
        return Ok(shape);
    }
    if let Some(shape) = p0_10_subsampled_reversible_mct_decode_shape(input, &metadata, options)? {
        return Ok(shape);
    }

    let _native_component_grid =
        validate_htj2k_native_component_grid_request(input, &metadata, options)?;

    require_native_full_decode_coverage(input, &metadata, options, general)?;

    if let Some(shape) =
        general_part1_mixed_format_decode_shape(input, &metadata, options, general)?
    {
        return Ok(shape);
    }
    decode_shape_from_metadata(&metadata, options)
}

/// Shape of a general Part 1 component request whose components differ in
/// precision or signedness. Inspection leaves `Metadata::image` unset for
/// such codestreams, since no single sample format describes them; the
/// decoded image reports its first selected component's format, with each
/// component's own format in its descriptor, so the shape does the same.
fn general_part1_mixed_format_decode_shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<Option<DecodeShape>> {
    if metadata.image.is_some()
        || !general_part1_component_decode_is_available(input, metadata, options, general)?
    {
        return Ok(None);
    }
    let codestream_bytes = served_general_part1_codestream(input, metadata, general)?;
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let indices =
        requested_codestream_component_indices(input, metadata, &options.requested_components)?;
    let info = part1_component_info(
        codestream_bytes,
        &ComponentSelection::Indices(indices.clone()),
        None,
    )?;
    let sample_format = info.first().ok_or_else(sample_size_overflow)?.sample_format;
    // Interleaved output needs one sample format, as decode requires.
    if options.target_layout == ComponentLayout::Interleaved
        && info
            .iter()
            .any(|component| component.sample_format != sample_format)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "interleaved output requires one sample format across the selected components",
        ));
    }
    let output_components = u16::try_from(indices.len()).map_err(|_| sample_size_overflow())?;
    let codestream_components = parsed.siz.component_count();
    Ok(Some(DecodeShape {
        width: parsed.image_width(),
        height: parsed.image_height(),
        codestream_components,
        colour_channels: codestream_components,
        output_components,
        sample_format,
        layout: options.target_layout,
        byte_order: sample_format.byte_order,
        color_model: component_decode_color_model(&options.requested_components, output_components),
        mode: DecodeMode::Components,
    }))
}

fn decode_owned_baseline(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    mut timings: Option<&mut NativeDecodeTimings>,
) -> Result<Option<Image>> {
    #[cfg(feature = "std")]
    let start = timings.as_ref().map(|_| std::time::Instant::now());
    let codestream_bytes = primary_part1_codestream_bytes(input, metadata)?;
    let Some(codestream_bytes) = codestream_bytes else {
        return Ok(None);
    };
    if !codestream::is_owned_baseline_profile(codestream_bytes) {
        return Ok(None);
    }

    #[cfg(feature = "std")]
    if let (Some(timings), Some(start)) = (timings.as_deref_mut(), start) {
        timings.core_preparation_ns += start.elapsed().as_nanos();
    }
    let decoded = if options.max_quality_layers.is_some() {
        let indices = requested_component_indices(metadata, &options.requested_components)?;
        codestream::decode_baseline_owned_components_selected_with_max_layers(
            codestream_bytes,
            &indices,
            options.max_quality_layers,
        )
    } else {
        match (&options.mode, &options.requested_components) {
            (DecodeMode::Rendered, _) => {
                codestream::decode_baseline_owned_rendered(codestream_bytes)
            }
            (DecodeMode::Components, ComponentSelection::All) => {
                #[cfg(feature = "std")]
                if let Some(timings) = timings.as_deref_mut() {
                    let (image, stages) =
                        codestream::decode_baseline_owned_components_production_profiled(
                            codestream_bytes,
                        )
                        .map_err(map_codestream_error)?;
                    timings.codestream = stages;
                    Ok(image)
                } else {
                    codestream::decode_baseline_owned_components(codestream_bytes)
                }
                #[cfg(not(feature = "std"))]
                codestream::decode_baseline_owned_components(codestream_bytes)
            }
            (DecodeMode::Components, ComponentSelection::Indices(indices)) => {
                codestream::decode_baseline_owned_components_selected(codestream_bytes, indices)
            }
        }
    };
    // A component request the owned decode refuses at header validation
    // belongs to the general Part 1 path, which
    // [`general_part1_serves_full_decode`] predicts.
    let decoded = match decoded {
        Err(codestream::CodestreamError::Unsupported { .. })
            if owned_baseline_refuses_component_request(input, metadata, options)? =>
        {
            return Ok(None);
        }
        decoded => decoded.map_err(map_codestream_error)?,
    };
    #[cfg(feature = "std")]
    let start = timings.as_ref().map(|_| std::time::Instant::now());
    let component_info = if options.mode == DecodeMode::Components {
        Some(part1_component_info(
            codestream_bytes,
            &options.requested_components,
            None,
        )?)
    } else {
        None
    };
    let image = decoded_baseline_to_image_with_component_info_impl(
        decoded,
        options,
        component_info,
        timings.as_deref_mut(),
    )?;
    #[cfg(feature = "std")]
    if let (Some(timings), Some(start)) = (timings, start) {
        timings.output_construction_ns = start.elapsed().as_nanos();
    }
    Ok(Some(image))
}

fn decode_bounded_jp2_sycc_420(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Image>> {
    if options.mode != DecodeMode::Rendered || !is_bounded_jp2_sycc_420_input(input, metadata)? {
        return Ok(None);
    }
    let codestream_bytes =
        primary_part1_codestream_bytes(input, metadata)?.ok_or_else(sample_size_overflow)?;
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|style| style.transform == codestream::WaveletTransform::Reversible53)
    {
        let partial_options = PartialDecodeOptions {
            target_layout: options.target_layout,
            ..PartialDecodeOptions::default()
        };
        return decode_bounded_jp2_sycc_420_with_policy(
            input,
            &partial_options,
            BoundedSyccMetadataPolicy::ExistingFullFrame,
        )
        .map(Some);
    }
    let native = codestream::decode_baseline_owned_components(codestream_bytes)
        .map_err(map_codestream_error)?;
    let rendered = render_bounded_sycc_420(native)?;
    decoded_baseline_to_image_with_component_info(rendered, options, None).map(Some)
}

fn decode_bounded_jp2_high_precision_greyscale(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Image>> {
    if options.mode != DecodeMode::Rendered
        || !is_bounded_jp2_high_precision_greyscale_input(input, metadata)?
    {
        return Ok(None);
    }
    let codestream_bytes =
        primary_part1_codestream_bytes(input, metadata)?.ok_or_else(sample_size_overflow)?;
    let native = codestream::decode_baseline_owned_components(codestream_bytes)
        .map_err(map_codestream_error)?;
    decoded_baseline_to_image_with_component_info(native, options, None).map(Some)
}

/// Project-selected full-frame sYCC projection for the bounded direct 4:2:0
/// JP2 profile. SIZ places chroma samples at even reference-grid coordinates;
/// each sample is held over its following 2 × 2 output block, with the final
/// sample extended to an odd right or bottom edge. Conversion uses binary64,
/// rounds each sRGB channel to the nearest integer, then clips to unsigned u8.
///
/// ISO/IEC 15444-1:2024, Annex B, B.1–B.2 (PDF pages 79–80), Annex I,
/// I.5.3.3 and Table I.10 (PDF pages 171–173), and J.14 (PDF page 216) define
/// the component locations and sYCC interpretation but do not select the
/// interpolation policy. ISO/IEC 15444-4:2024, Annex G, G.1–G.4 and Table G.1
/// (PDF pages 47–49) supplies the full-resolution sRGB comparison boundary.
/// The reviewed retrieval revisions were `34e5d1639b9f121807e620c001893ca9d2c8f977`
/// and `725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7` respectively.
fn render_bounded_sycc_420(decoded: codestream::DecodedImage) -> Result<codestream::DecodedImage> {
    if decoded.bits_per_sample != 8
        || decoded.signed
        || decoded.width == 0
        || decoded.height == 0
        || decoded.components.len() != 3
    {
        return Err(J2kError::InternalInvariant {
            message: "bounded sYCC projection received incompatible native components".into(),
        });
    }
    let width = usize::try_from(decoded.width).map_err(|_| sample_size_overflow())?;
    let height = usize::try_from(decoded.height).map_err(|_| sample_size_overflow())?;
    let chroma_width =
        usize::try_from(decoded.width.div_ceil(2)).map_err(|_| sample_size_overflow())?;
    let chroma_height =
        usize::try_from(decoded.height.div_ceil(2)).map_err(|_| sample_size_overflow())?;
    let luma_samples = width.checked_mul(height).ok_or_else(sample_size_overflow)?;
    let chroma_samples = chroma_width
        .checked_mul(chroma_height)
        .ok_or_else(sample_size_overflow)?;
    let [luma, cb, cr] = decoded.components.as_slice() else {
        unreachable!("component count was checked")
    };
    if luma.samples.len() != luma_samples
        || cb.samples.len() != chroma_samples
        || cr.samples.len() != chroma_samples
    {
        return Err(J2kError::InternalInvariant {
            message: "bounded sYCC native plane lengths disagree with SIZ geometry".into(),
        });
    }

    let mut red = Vec::with_capacity(luma_samples);
    let mut green = Vec::with_capacity(luma_samples);
    let mut blue = Vec::with_capacity(luma_samples);
    for y in 0..height {
        for x in 0..width {
            let luma = f64::from(luma.samples[y * width + x]);
            let chroma_offset = (y / 2) * chroma_width + x / 2;
            let cb = f64::from(cb.samples[chroma_offset]) - 128.0;
            let cr = f64::from(cr.samples[chroma_offset]) - 128.0;
            red.push(round_and_clip_u8(luma + 1.402 * cr));
            green.push(round_and_clip_u8(luma - 0.344_13 * cb - 0.714_14 * cr));
            blue.push(round_and_clip_u8(luma + 1.772 * cb));
        }
    }

    Ok(codestream::DecodedImage {
        width: decoded.width,
        height: decoded.height,
        bits_per_sample: 8,
        signed: false,
        components: [red, green, blue]
            .into_iter()
            .map(|samples| codestream::DecodedComponent { samples })
            .collect(),
    })
}

fn round_and_clip_u8(value: f64) -> u8 {
    if value < 0.5 {
        0
    } else if value >= 254.5 {
        255
    } else {
        (value + 0.5) as u8
    }
}

#[derive(Debug)]
struct BoundedSyccPartialPlan<'a> {
    requested_region: Region,
    prepared: codestream::PreparedPart1ComponentDecode<'a>,
    route: BoundedSyccPartialRoute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundedSyccPartialRoute {
    PreparedSelective,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundedSyccMetadataPolicy {
    ExistingFullFrame,
    DirectPartial,
}

fn bounded_sycc_output_info(region: Region, layout: ComponentLayout) -> Result<ImageInfo> {
    ImageInfo::new(
        region.width,
        region.height,
        3,
        SampleFormat::U8,
        ColorModel::Rgb,
        layout,
    )
}

fn bounded_sycc_output_components(region: Region) -> Vec<ComponentInfo> {
    (0..3)
        .map(|_| ComponentInfo {
            source_component: None,
            width: region.width,
            height: region.height,
            x_origin: region.x,
            y_origin: region.y,
            horizontal_separation: 1,
            vertical_separation: 1,
            sample_format: SampleFormat::U8,
        })
        .collect()
}

fn validate_bounded_sycc_partial_options(
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Region> {
    if options.tile.is_some() {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered partial sYCC decode does not accept tile selection",
        ));
    }
    if options.resolution != ResolutionLevel::Full {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered partial sYCC decode supports full resolution only",
        ));
    }
    if !matches!(options.components, ComponentSelection::All) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "rendered partial sYCC decode requires all rendered channels",
        ));
    }
    if options.max_quality_layers.is_some() {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered partial sYCC decode does not accept a quality-layer limit",
        ));
    }
    if !matches!(
        options.target_layout,
        ComponentLayout::Planar | ComponentLayout::Interleaved
    ) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "rendered partial sYCC decode requires planar or interleaved output",
        ));
    }
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered partial decode requires JP2 image dimensions",
        )
    })?;
    let region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    });
    if region.width == 0 || region.height == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "region",
            message: "rendered partial region dimensions must be greater than zero",
        });
    }
    let x1 = region
        .x
        .checked_add(region.width)
        .ok_or_else(sample_size_overflow)?;
    let y1 = region
        .y
        .checked_add(region.height)
        .ok_or_else(sample_size_overflow)?;
    if x1 > image.width || y1 > image.height {
        return Err(J2kError::InvalidParameter {
            parameter: "region",
            message: "rendered partial region must fit inside the JP2 image bounds",
        });
    }
    Ok(region)
}

fn bounded_sycc_partial_metadata_is_direct(container: &container::Container) -> bool {
    let Some(header) = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
    else {
        return false;
    };
    let Some(header_end) = header.data_offset.checked_add(header.data_len) else {
        return false;
    };
    container.boxes.iter().all(|record| {
        if record.header_offset >= header.data_offset && record.header_offset < header_end {
            matches!(
                record.box_type,
                container::boxes::IMAGE_HEADER
                    | container::boxes::BITS_PER_COMPONENT
                    | container::boxes::COLOR_SPECIFICATION
            )
        } else {
            matches!(
                record.box_type,
                container::boxes::SIGNATURE
                    | container::boxes::FILE_TYPE
                    | container::boxes::JP2_HEADER
                    | container::boxes::CONTIGUOUS_CODESTREAM
            )
        }
    })
}

fn prepare_bounded_jp2_sycc_partial<'a>(
    input: &'a [u8],
    options: &PartialDecodeOptions,
    metadata_policy: BoundedSyccMetadataPolicy,
) -> Result<BoundedSyccPartialPlan<'a>> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    let metadata = inspect(input, &InspectOptions::default())?;
    if metadata.format != InputFormat::Jp2 {
        return Err(unsupported(
            UnsupportedFeature::InputFormat,
            "rendered partial decode requires one JP2 Part 1 image",
        ));
    }
    let region = validate_bounded_sycc_partial_options(&metadata, options)?;
    let container = container::parse(input).map_err(map_container_error)?;
    let codestream_bytes = container
        .primary_codestream(input)
        .map_err(map_container_error)?
        .ok_or_else(|| {
            unsupported(
                UnsupportedFeature::InputFormat,
                "rendered partial JP2 input has no contiguous codestream",
            )
        })?;
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let direct_partial_metadata = metadata_policy == BoundedSyccMetadataPolicy::DirectPartial;
    if !is_bounded_jp2_sycc_420_profile(&container, codestream_bytes, &parsed)
        || (direct_partial_metadata && !bounded_sycc_partial_metadata_is_direct(&container))
        || (direct_partial_metadata
            && !codestream_bytes.ends_with(&codestream::Marker::Eoc.code().to_be_bytes()))
    {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "rendered partial decode is limited to the direct unsigned 8-bit JP2 sYCC 4:2:0 profile",
        ));
    }
    let coding_style = parsed.uniform_effective_coding_style().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered partial decode requires one uniform Part 1 coding style",
        )
    })?;
    if coding_style.transform != codestream::WaveletTransform::Reversible53 {
        return Err(unsupported(
            UnsupportedFeature::WaveletTransform,
            "rendered partial decode requires reversible 5/3 coding",
        ));
    }
    let x1 = region
        .x
        .checked_add(region.width)
        .ok_or_else(sample_size_overflow)?;
    let y1 = region
        .y
        .checked_add(region.height)
        .ok_or_else(sample_size_overflow)?;
    let source_x = region.x - region.x % 2;
    let source_y = region.y - region.y % 2;
    let components = [0_u16, 1, 2];
    let prepared = codestream::prepare_part1_component_decode(
        codestream_bytes,
        codestream::Part1ComponentDecodeRequest {
            component_indices: &components,
            region: codestream::TileRegionRequest {
                x: source_x,
                y: source_y,
                width: x1.checked_sub(source_x).ok_or_else(sample_size_overflow)?,
                height: y1.checked_sub(source_y).ok_or_else(sample_size_overflow)?,
            },
            discard_levels: 0,
            max_layers: None,
        },
    )
    .map_err(map_codestream_error)?;
    Ok(BoundedSyccPartialPlan {
        requested_region: region,
        prepared,
        route: BoundedSyccPartialRoute::PreparedSelective,
    })
}

fn execute_bounded_sycc_partial(
    plan: &BoundedSyccPartialPlan<'_>,
    layout: ComponentLayout,
) -> Result<(Image, codestream::DecodeStageTimings)> {
    debug_assert_eq!(plan.route, BoundedSyccPartialRoute::PreparedSelective);
    let outputs = plan.prepared.component_outputs();
    let mut native = outputs
        .iter()
        .map(|output| {
            let len = usize::try_from(output.width)
                .ok()
                .and_then(|width| {
                    usize::try_from(output.height)
                        .ok()
                        .and_then(|height| width.checked_mul(height))
                })
                .ok_or_else(sample_size_overflow)?;
            Ok(alloc::vec![0_u8; len])
        })
        .collect::<Result<Vec<_>>>()?;
    let mut planes = native
        .iter_mut()
        .zip(outputs)
        .map(|(samples, output)| codestream::ComponentPlaneMut {
            samples,
            stride_bytes: usize::try_from(output.width).unwrap_or(usize::MAX),
        })
        .collect::<Vec<_>>();
    let mut workspace = codestream::Part1ComponentDecodeWorkspace::new();
    let timings =
        codestream::execute_prepared_part1_component_decode_into_with_workspace_and_options(
            &plan.prepared,
            &mut planes,
            &mut workspace,
            codestream::PreparedPart1ExecutionOptions {
                instrumentation: codestream::DecodeInstrumentation::WorkCounters,
                ..codestream::PreparedPart1ExecutionOptions::default()
            },
        )
        .map_err(map_codestream_error)?;
    let [luma_info, cb_info, cr_info] = outputs else {
        return Err(J2kError::InternalInvariant {
            message: "rendered partial plan did not retain three source components".into(),
        });
    };
    let [luma, cb, cr] = native.as_slice() else {
        unreachable!("source plane count follows prepared outputs")
    };
    let width = usize::try_from(plan.requested_region.width).map_err(|_| sample_size_overflow())?;
    let height =
        usize::try_from(plan.requested_region.height).map_err(|_| sample_size_overflow())?;
    let pixels = width.checked_mul(height).ok_or_else(sample_size_overflow)?;
    let luma_width = usize::try_from(luma_info.width).map_err(|_| sample_size_overflow())?;
    let cb_width = usize::try_from(cb_info.width).map_err(|_| sample_size_overflow())?;
    if cb_info.x_origin != cr_info.x_origin
        || cb_info.y_origin != cr_info.y_origin
        || cb_info.width != cr_info.width
        || cb_info.height != cr_info.height
        || cb_info.horizontal_separation != cr_info.horizontal_separation
        || cb_info.vertical_separation != cr_info.vertical_separation
        || cb_info.bits_per_sample != cr_info.bits_per_sample
        || cb_info.signed != cr_info.signed
    {
        return Err(J2kError::InternalInvariant {
            message: "rendered partial chroma plans disagree".into(),
        });
    }
    let luma_x_offset = usize::try_from(plan.requested_region.x - luma_info.x_origin)
        .map_err(|_| sample_size_overflow())?;
    let luma_y_offset = usize::try_from(plan.requested_region.y - luma_info.y_origin)
        .map_err(|_| sample_size_overflow())?;
    let mut red = Vec::with_capacity(pixels);
    let mut green = Vec::with_capacity(pixels);
    let mut blue = Vec::with_capacity(pixels);
    for y in 0..height {
        let absolute_y = usize::try_from(plan.requested_region.y)
            .map_err(|_| sample_size_overflow())?
            .checked_add(y)
            .ok_or_else(sample_size_overflow)?;
        for x in 0..width {
            let absolute_x = usize::try_from(plan.requested_region.x)
                .map_err(|_| sample_size_overflow())?
                .checked_add(x)
                .ok_or_else(sample_size_overflow)?;
            let luma_offset = (luma_y_offset + y)
                .checked_mul(luma_width)
                .and_then(|offset| offset.checked_add(luma_x_offset + x))
                .ok_or_else(sample_size_overflow)?;
            let chroma_x = u32::try_from(absolute_x / 2)
                .map_err(|_| sample_size_overflow())?
                .checked_sub(cb_info.x_origin)
                .ok_or_else(sample_size_overflow)?;
            let chroma_y = u32::try_from(absolute_y / 2)
                .map_err(|_| sample_size_overflow())?
                .checked_sub(cb_info.y_origin)
                .ok_or_else(sample_size_overflow)?;
            let chroma_offset = usize::try_from(chroma_y)
                .map_err(|_| sample_size_overflow())?
                .checked_mul(cb_width)
                .and_then(|offset| offset.checked_add(usize::try_from(chroma_x).ok()?))
                .ok_or_else(sample_size_overflow)?;
            let y = f64::from(*luma.get(luma_offset).ok_or_else(sample_size_overflow)?);
            let cb = f64::from(*cb.get(chroma_offset).ok_or_else(sample_size_overflow)?) - 128.0;
            let cr = f64::from(*cr.get(chroma_offset).ok_or_else(sample_size_overflow)?) - 128.0;
            red.push(round_and_clip_u8(y + 1.402 * cr));
            green.push(round_and_clip_u8(y - 0.344_13 * cb - 0.714_14 * cr));
            blue.push(round_and_clip_u8(y + 1.772 * cb));
        }
    }
    let decoded = codestream::DecodedImage {
        width: plan.requested_region.width,
        height: plan.requested_region.height,
        bits_per_sample: 8,
        signed: false,
        components: [red, green, blue]
            .into_iter()
            .map(|samples| codestream::DecodedComponent { samples })
            .collect(),
    };
    let options = DecodeOptions {
        mode: DecodeMode::Rendered,
        target_layout: layout,
        ..DecodeOptions::default()
    };
    let image = decoded_baseline_to_image_with_component_info(
        decoded,
        &options,
        Some(bounded_sycc_output_components(plan.requested_region)),
    )?;
    Ok((image, timings))
}

fn decode_bounded_jp2_sycc_420_with_policy(
    input: &[u8],
    options: &PartialDecodeOptions,
    metadata_policy: BoundedSyccMetadataPolicy,
) -> Result<Image> {
    let plan = prepare_bounded_jp2_sycc_partial(input, options, metadata_policy)?;
    execute_bounded_sycc_partial(&plan, options.target_layout).map(|(image, _)| image)
}

/// Rendered output is formed after the inverse component transformation, so
/// it has no codestream-domain form.
fn refuse_rendered_codestream_domain(options: &PartialDecodeOptions) -> Result<()> {
    if options.component_domain == ComponentDomain::Codestream {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "rendered output has no codestream-domain form",
        ));
    }
    Ok(())
}

/// Decode a non-empty full-resolution image-relative rectangle from the
/// bounded direct JP2 sYCC 4:2:0 profile into owned rendered RGB buffers.
pub fn decode_rendered_partial(input: &[u8], options: &PartialDecodeOptions) -> Result<Image> {
    refuse_rendered_codestream_domain(options)?;
    enforce_partial_decode_limits(input, options, DecodeMode::Rendered)?;
    decode_bounded_jp2_sycc_420_with_policy(
        input,
        options,
        BoundedSyccMetadataPolicy::DirectPartial,
    )
}

/// Resolve the exact rendered RGB output description for a bounded partial
/// JP2 sYCC request without allocating output samples.
pub fn decode_rendered_partial_info(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<ImageInfo> {
    refuse_rendered_codestream_domain(options)?;
    enforce_partial_decode_limits(input, options, DecodeMode::Rendered)?;
    let plan =
        prepare_bounded_jp2_sycc_partial(input, options, BoundedSyccMetadataPolicy::DirectPartial)?;
    bounded_sycc_output_info(plan.requested_region, options.target_layout)
}

/// Decode a bounded partial JP2 sYCC request transactionally into caller-owned
/// RGB storage. The target is not modified unless reconstruction and
/// projection both succeed.
pub fn decode_rendered_partial_into(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &PartialDecodeOptions,
) -> Result<()> {
    validate_image_view_mut(target)?;
    let mut owned_options = options.clone();
    owned_options.target_layout = match target {
        ImageViewMut::Planar { .. } => ComponentLayout::Planar,
        ImageViewMut::Interleaved { .. } => ComponentLayout::Interleaved,
    };
    let expected = decode_rendered_partial_info(input, &owned_options)?;
    validate_decode_target(&expected, target)?;
    let decoded = decode_rendered_partial(input, &owned_options)?;
    copy_image_into_target(&decoded, target)
}

fn is_p0_10_decode_request(options: &DecodeOptions) -> bool {
    !options.allow_best_effort_backend_decode
        && options.mode == DecodeMode::Components
        && matches!(&options.requested_components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

fn decode_owned_part1_p0_10_subsampled_reversible_mct(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Image>> {
    if !is_p0_10_decode_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_10_subsampled_reversible_mct_component_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let decoded =
        codestream::decode_part1_p0_10_subsampled_reversible_mct_component_zero(codestream_bytes)
            .map_err(map_codestream_error)?;
    let component_info =
        part1_component_info(codestream_bytes, &options.requested_components, None)?;
    decoded_baseline_to_image_with_component_info(decoded, options, Some(component_info)).map(Some)
}

fn p0_10_subsampled_reversible_mct_decode_shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<DecodeShape>> {
    if !is_p0_10_decode_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_10_subsampled_reversible_mct_component_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let sample_format = metadata
        .image
        .as_ref()
        .map(|image| image.sample_format)
        .ok_or_else(sample_size_overflow)?;
    Ok(Some(DecodeShape {
        width: 64,
        height: 64,
        codestream_components: 3,
        colour_channels: 3,
        output_components: 1,
        sample_format,
        layout: ComponentLayout::Planar,
        byte_order: sample_format.byte_order,
        color_model: ColorModel::Unknown,
        mode: DecodeMode::Components,
    }))
}

fn is_p0_13_decode_request(options: &DecodeOptions) -> bool {
    !options.allow_best_effort_backend_decode
        && options.mode == DecodeMode::Components
        && matches!(&options.requested_components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

fn decode_owned_part1_p0_13_high_component_progression(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Image>> {
    if !is_p0_13_decode_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_13_high_component_progression_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let decoded =
        codestream::decode_part1_p0_13_high_component_progression_component_zero(codestream_bytes)
            .map_err(map_codestream_error)?;
    let component_info =
        part1_component_info(codestream_bytes, &options.requested_components, None)?;
    decoded_baseline_to_image_with_component_info(decoded, options, Some(component_info)).map(Some)
}

fn p0_13_high_component_progression_decode_shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<DecodeShape>> {
    if !is_p0_13_decode_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_13_high_component_progression_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let sample_format = metadata
        .image
        .as_ref()
        .map(|image| image.sample_format)
        .ok_or_else(sample_size_overflow)?;
    Ok(Some(DecodeShape {
        width: 1,
        height: 1,
        codestream_components: 257,
        colour_channels: 257,
        output_components: 1,
        sample_format,
        layout: ComponentLayout::Planar,
        byte_order: sample_format.byte_order,
        color_model: ColorModel::Unknown,
        mode: DecodeMode::Components,
    }))
}

fn primary_part1_codestream_bytes<'a>(
    input: &'a [u8],
    metadata: &Metadata,
) -> Result<Option<&'a [u8]>> {
    match metadata.format {
        InputFormat::J2kCodestream => Ok(Some(input)),
        InputFormat::Jp2 => {
            let container = container::parse(input).map_err(map_container_error)?;
            container
                .primary_codestream(input)
                .map_err(map_container_error)
        }
        _ => Ok(None),
    }
}

#[cfg(feature = "std")]
fn primary_htj2k_codestream_bytes<'a>(
    input: &'a [u8],
    metadata: &Metadata,
) -> Result<Option<&'a [u8]>> {
    match metadata.format {
        InputFormat::Htj2kCodestream => Ok(Some(input)),
        InputFormat::Jph => {
            let container = container::parse(input).map_err(map_container_error)?;
            container
                .primary_codestream(input)
                .map_err(map_container_error)
        }
        _ => Ok(None),
    }
}

fn validate_htj2k_native_component_grid_request(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<Vec<ComponentInfo>>> {
    #[cfg(not(feature = "std"))]
    {
        let _ = (input, metadata, options);
        Ok(None)
    }
    #[cfg(feature = "std")]
    {
        let Some(codestream_bytes) = primary_htj2k_codestream_bytes(input, metadata)? else {
            return Ok(None);
        };
        let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
        if codestream::ht_lossy::is_profile(codestream_bytes, &parsed)
            && (options.mode != DecodeMode::Components
                || !matches!(options.requested_components, ComponentSelection::All))
        {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "full-image irreversible HT requires all native components; rendered and subset output are not admitted",
            ));
        }
        let Some(prepared) =
            codestream::prepare_htj2k_native_component_grid_decode(codestream_bytes)
                .map_err(map_codestream_error)?
        else {
            return Ok(None);
        };
        if metadata.format != InputFormat::Htj2kCodestream {
            return Err(unsupported(
                UnsupportedFeature::InputFormat,
                "native HTJ2K component-grid decode is limited to a raw codestream",
            ));
        }
        let component_zero = (!prepared.requires_component_zero_selection()
            && matches!(&options.requested_components, ComponentSelection::All))
            || matches!(
                &options.requested_components,
                ComponentSelection::Indices(indices) if indices.as_slice() == [0]
            );
        if options.mode != DecodeMode::Components
            || options.target_layout != ComponentLayout::Planar
            || !component_zero
        {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "native HTJ2K component-grid decode requires planar component zero without resampling",
            ));
        }
        let components =
            part1_component_info(codestream_bytes, &options.requested_components, None)?;
        if components.len() != 1
            || (components[0].width, components[0].height)
                != (prepared.output_width(), prepared.output_height())
        {
            return Err(sample_size_overflow());
        }
        Ok(Some(components))
    }
}

fn reject_unsupported_rendered_projection(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if options.mode != DecodeMode::Rendered {
        return Ok(());
    }

    let mut bounded_high_precision_greyscale = false;
    if metadata.format == InputFormat::Jp2 {
        let container = container::parse(input).map_err(map_container_error)?;
        let primary = container
            .primary_codestream(input)
            .map_err(map_container_error)?;
        let parsed = primary
            .map(codestream::parse)
            .transpose()
            .map_err(map_codestream_error)?;
        if let Some((feature, detail)) =
            unsupported_container_presentation(input, &container, primary.zip(parsed.as_ref()))?
        {
            return Err(unsupported(feature, detail));
        }
        bounded_high_precision_greyscale =
            primary
                .zip(parsed.as_ref())
                .is_some_and(|(bytes, codestream)| {
                    is_bounded_jp2_high_precision_greyscale_profile(&container, bytes, codestream)
                });
    }

    if metadata
        .image
        .as_ref()
        .is_some_and(|image| image.sample_format.bits_per_sample > 8 || image.sample_format.signed)
        && !bounded_high_precision_greyscale
    {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "rendered projection from high-bit-depth or signed component samples is not implemented",
        ));
    }

    Ok(())
}

fn is_bounded_jp2_high_precision_greyscale_input(
    input: &[u8],
    metadata: &Metadata,
) -> Result<bool> {
    if metadata.format != InputFormat::Jp2 {
        return Ok(false);
    }
    let container = container::parse(input).map_err(map_container_error)?;
    let Some(codestream_bytes) = container
        .primary_codestream(input)
        .map_err(map_container_error)?
    else {
        return Ok(false);
    };
    let codestream = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    Ok(is_bounded_jp2_high_precision_greyscale_profile(
        &container,
        codestream_bytes,
        &codestream,
    ))
}

fn reject_unsupported_part1_rendered_sampling(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if options.mode != DecodeMode::Rendered {
        return Ok(());
    }
    if is_bounded_jp2_sycc_420_input(input, metadata)? {
        return Ok(());
    }
    if let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? {
        let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
        if metadata.format == InputFormat::Jp2 {
            // Select JP2 default-image geometry only at this container
            // presentation boundary. Pixel projection remains held.
            let _default_image_geometry = jp2_default_image_geometry(&parsed)?;
        }
        if codestream::is_supported_part1_native_subsampled_component_profile(&parsed) {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "rendered output does not implicitly resample unequal native component grids; request planar component mode",
            ));
        }
    }
    Ok(())
}

fn is_bounded_jp2_sycc_420_input(input: &[u8], metadata: &Metadata) -> Result<bool> {
    if metadata.format != InputFormat::Jp2 {
        return Ok(false);
    }
    let container = container::parse(input).map_err(map_container_error)?;
    let Some(codestream_bytes) = container
        .primary_codestream(input)
        .map_err(map_container_error)?
    else {
        return Ok(false);
    };
    let codestream = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    Ok(is_bounded_jp2_sycc_420_profile(
        &container,
        codestream_bytes,
        &codestream,
    ))
}

fn jp2_default_image_geometry(
    codestream: &codestream::Codestream,
) -> Result<codestream::geometry::CommonGridPlan> {
    codestream::geometry::CommonGridPlan::new(
        codestream
            .siz
            .image_reference_rect()
            .map_err(map_codestream_error)?,
        &codestream.siz.components,
    )
    .map_err(map_codestream_error)
}

fn validate_native_best_effort_decode_request(metadata: &Metadata) -> Result<()> {
    if matches!(
        metadata.format,
        InputFormat::Jph | InputFormat::Htj2kCodestream | InputFormat::Unknown
    ) {
        return Err(unsupported(
            UnsupportedFeature::InputFormat,
            "native best-effort decode is limited to JP2 and raw J2K Part 1 inputs",
        ));
    }
    Ok(())
}

fn require_native_full_decode_coverage(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<()> {
    if native_full_decode_is_available(input, metadata)?
        || general_part1_component_decode_is_available(input, metadata, options, general)?
    {
        return Ok(());
    }

    require_supported_metadata(metadata)?;
    Err(native_decode_unsupported(metadata, options))
}

fn native_full_decode_is_available(input: &[u8], metadata: &Metadata) -> Result<bool> {
    if matches!(
        metadata.format,
        InputFormat::Htj2kCodestream | InputFormat::Jph
    ) {
        let codestream_bytes = match metadata.format {
            InputFormat::Htj2kCodestream => Some(input),
            InputFormat::Jph => {
                let container = container::parse(input).map_err(map_container_error)?;
                container
                    .primary_codestream(input)
                    .map_err(map_container_error)?
            }
            _ => None,
        };
        let Some(codestream_bytes) = codestream_bytes else {
            return Ok(false);
        };
        #[cfg(feature = "std")]
        {
            let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
            return Ok(
                codestream::is_htj2k_lossless_profile(codestream_bytes, &parsed)
                    || codestream::ht_lossy::is_profile(codestream_bytes, &parsed)
                    || (metadata.format == InputFormat::Htj2kCodestream
                        && codestream::is_htj2k_native_component_grid_profile(
                            codestream_bytes,
                            &parsed,
                        )),
            );
        }
        #[cfg(not(feature = "std"))]
        {
            let _ = codestream_bytes;
            return Ok(false);
        }
    }

    Ok(primary_part1_codestream_bytes(input, metadata)?
        .is_some_and(codestream::is_owned_baseline_profile))
}

fn native_decode_unsupported(metadata: &Metadata, options: &DecodeOptions) -> J2kError {
    let feature = match metadata.format {
        InputFormat::Jp2 | InputFormat::J2kCodestream => match options.mode {
            DecodeMode::Rendered => UnsupportedFeature::EntropyCoder,
            DecodeMode::Components => UnsupportedFeature::ComponentLayout,
        },
        _ => UnsupportedFeature::InputFormat,
    };
    unsupported(
        feature,
        "native decode coverage is limited to structurally admitted algorithmic Part 1 and HTJ2K profiles; unsupported inputs are not routed to a third-party codec",
    )
}

fn decode_shape_from_metadata(metadata: &Metadata, options: &DecodeOptions) -> Result<DecodeShape> {
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::ComponentLayout,
            "decode shape requires image metadata before decode support can be enabled",
        )
    })?;
    let colour_channels = match options.mode {
        DecodeMode::Rendered => colour_channel_count(image.color_model, image.components)?,
        DecodeMode::Components => image.components,
    };
    let output_components = match (&options.mode, &options.requested_components) {
        (DecodeMode::Rendered, _) => colour_channels,
        (DecodeMode::Components, ComponentSelection::All) => image.components,
        (DecodeMode::Components, ComponentSelection::Indices(indices)) => {
            u16::try_from(indices.len()).map_err(|_| sample_size_overflow())?
        }
    };

    Ok(DecodeShape {
        width: image.width,
        height: image.height,
        codestream_components: image.components,
        colour_channels,
        output_components,
        sample_format: image.sample_format,
        layout: options.target_layout,
        byte_order: image.sample_format.byte_order,
        color_model: match options.mode {
            DecodeMode::Rendered => image.color_model,
            DecodeMode::Components => {
                component_decode_color_model(&options.requested_components, output_components)
            }
        },
        mode: options.mode,
    })
}

fn colour_channel_count(color_model: ColorModel, components: u16) -> Result<u16> {
    match color_model {
        ColorModel::Grayscale => Ok(1),
        ColorModel::Rgb | ColorModel::YCbCr => Ok(3),
        ColorModel::Rgba | ColorModel::RgbaPremultiplied => Ok(4),
        ColorModel::Unknown if (1..=4).contains(&components) => Ok(components),
        ColorModel::Unknown => Err(unsupported(
            UnsupportedFeature::ColorModel,
            "rendered channel count cannot be resolved for unknown color models",
        )),
    }
}

fn component_decode_color_model(
    selection: &ComponentSelection,
    output_components: u16,
) -> ColorModel {
    match (selection, output_components) {
        (ComponentSelection::All, 1) => ColorModel::Grayscale,
        (ComponentSelection::All, 3) => ColorModel::Rgb,
        _ => ColorModel::Unknown,
    }
}

fn decoded_baseline_to_image_with_component_info(
    decoded: codestream::DecodedImage,
    options: &DecodeOptions,
    component_info: Option<Vec<ComponentInfo>>,
) -> Result<Image> {
    decoded_baseline_to_image_with_component_info_impl(decoded, options, component_info, None)
}

fn decoded_baseline_to_image_with_component_info_impl(
    decoded: codestream::DecodedImage,
    options: &DecodeOptions,
    component_info: Option<Vec<ComponentInfo>>,
    mut timings: Option<&mut NativeDecodeTimings>,
) -> Result<Image> {
    let component_len = decoded.components.len();
    if component_len == 0 || component_len > usize::from(u16::MAX) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "owned baseline decode returned an invalid component-plane count",
        ));
    }
    if options.mode == DecodeMode::Rendered && !matches!(component_len, 1 | 3) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "rendered baseline decode currently returns grayscale or RGB output",
        ));
    }
    let component_count = u16::try_from(component_len).map_err(|_| sample_size_overflow())?;
    let color_model = match options.mode {
        DecodeMode::Components => {
            component_decode_color_model(&options.requested_components, component_count)
        }
        DecodeMode::Rendered => match component_len {
            1 => ColorModel::Grayscale,
            3 => ColorModel::Rgb,
            _ => {
                unreachable!("rendered component count was checked above")
            }
        },
    };

    let info = ImageInfo::new(
        decoded.width,
        decoded.height,
        component_count,
        decoded_sample_format(&decoded)?,
        color_model,
        options.target_layout,
    )?;
    let planes = decoded
        .components
        .into_iter()
        .map(|component| component.samples)
        .collect::<Vec<_>>();
    let component_info = component_info
        .unwrap_or_else(|| uniform_component_info(&info, options.mode == DecodeMode::Components));
    if component_info.len() != component_len {
        return Err(J2kError::InternalInvariant {
            message: "decoded component metadata count did not match output planes".into(),
        });
    }
    if options.target_layout == ComponentLayout::Interleaved
        && component_info.iter().any(|component| {
            component.width != decoded.width
                || component.height != decoded.height
                || component.sample_format != info.sample_format
        })
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "interleaved component output requires identical dimensions and sample formats; use planar output for heterogeneous components",
        ));
    }

    #[cfg(feature = "std")]
    let start = timings.as_ref().map(|_| std::time::Instant::now());
    let result = match options.target_layout {
        ComponentLayout::Planar => {
            if let Some(timings) = timings.as_deref_mut() {
                timings.packing_route = NativePackingRoute::PlanarMove;
            }
            Ok(Image {
                component_info,
                info,
                data: ImageData::Planes(planes),
            })
        }
        ComponentLayout::Interleaved => {
            let samples = if planes.len() == 1 {
                if let Some(timings) = timings.as_deref_mut() {
                    timings.packing_route = NativePackingRoute::SinglePlaneMove;
                }
                planes.into_iter().next().ok_or_else(sample_size_overflow)?
            } else {
                if let Some(timings) = timings.as_deref_mut() {
                    timings.packing_route = match (planes.len(), info.sample_format) {
                        (3, SampleFormat::U8) => NativePackingRoute::RgbU8,
                        (3, SampleFormat::U16_LE) => NativePackingRoute::RgbU16,
                        _ => NativePackingRoute::GenericInterleaved,
                    };
                }
                interleave_planes(&planes, decoded.width, decoded.height, info.sample_format)?
            };
            Ok(Image {
                data: ImageData::Interleaved(samples),
                component_info,
                info,
            })
        }
    };
    #[cfg(feature = "std")]
    if let (Some(timings), Some(start)) = (timings, start) {
        timings.packing_ns = start.elapsed().as_nanos();
    }
    result
}

fn is_direct_selective_part1_component_profile(codestream_bytes: &[u8]) -> bool {
    codestream::parse(codestream_bytes).is_ok_and(|parsed| {
        let native_subsampled =
            codestream::is_supported_part1_native_subsampled_component_profile(&parsed);
        (native_subsampled
            && parsed
                .uniform_effective_coding_style()
                .is_some_and(|style| style.transform == codestream::WaveletTransform::Reversible53))
            || (!native_subsampled
                && (codestream::is_owned_baseline_profile(codestream_bytes)
                    || codestream::is_supported_part1_selective_reversible_mct_region_profile(
                        &parsed,
                    )
                    || codestream::is_supported_part1_bounded_poc_component_profile(
                        codestream_bytes,
                        &parsed,
                    )
                    || codestream::is_supported_part1_selective_irreversible97_component_profile(
                        codestream_bytes,
                        &parsed,
                    )))
    })
}

fn is_native_multitile_partial_profile(
    metadata: &Metadata,
    codestream_bytes: &[u8],
    codestream: &codestream::Codestream,
) -> bool {
    metadata.format == InputFormat::J2kCodestream
        && codestream::is_supported_part1_native_multitile_partial_profile(
            codestream_bytes,
            codestream,
        )
}

fn has_multiple_part1_tiles(codestream: &codestream::Codestream) -> bool {
    codestream
        .siz
        .tile_count_x()
        .ok()
        .zip(codestream.siz.tile_count_y().ok())
        .is_some_and(|(x, y)| x > 1 || y > 1)
}

fn part1_component_info(
    codestream_bytes: &[u8],
    selection: &ComponentSelection,
    region: Option<Region>,
) -> Result<Vec<ComponentInfo>> {
    part1_component_info_at_resolution(codestream_bytes, selection, region, 0)
}

fn part1_component_info_at_resolution(
    codestream_bytes: &[u8],
    selection: &ComponentSelection,
    region: Option<Region>,
    discard_levels: u8,
) -> Result<Vec<ComponentInfo>> {
    let codestream = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let image = codestream
        .siz
        .image_reference_rect()
        .map_err(map_codestream_error)?;
    let reference_region = match region {
        Some(region) => codestream::geometry::ReferenceGridRect::from_image_relative(
            image,
            region.x,
            region.y,
            region.width,
            region.height,
        )
        .map_err(map_codestream_error)?,
        None => image,
    };
    let component_indices = match selection {
        ComponentSelection::All => (0..codestream.siz.component_count()).collect::<Vec<_>>(),
        ComponentSelection::Indices(indices) => indices.clone(),
    };
    component_indices
        .into_iter()
        .map(|component_index| {
            let component = codestream
                .siz
                .components
                .get(usize::from(component_index))
                .ok_or_else(sample_size_overflow)?;
            let component_region = reference_region
                .to_component_grid(
                    component.horizontal_separation,
                    component.vertical_separation,
                )
                .map_err(|_| J2kError::InvalidParameter {
                    parameter: "region",
                    message:
                        "non-empty reference region maps to an empty native component rectangle",
                })?;
            let (x_origin, y_origin, width, height) = if discard_levels == 0 {
                (
                    component_region.x0(),
                    component_region.y0(),
                    component_region.width(),
                    component_region.height(),
                )
            } else {
                let reduced = component_region
                    .reduce(discard_levels)
                    .map_err(map_codestream_error)?;
                (
                    reduced.x0(),
                    reduced.y0(),
                    reduced.width(),
                    reduced.height(),
                )
            };
            let byte_order = (component.bits_per_sample > 8).then_some(SampleEndian::Little);
            Ok(ComponentInfo {
                source_component: Some(component_index),
                width,
                height,
                x_origin,
                y_origin,
                horizontal_separation: component.horizontal_separation,
                vertical_separation: component.vertical_separation,
                sample_format: SampleFormat::with_byte_order(
                    component.bits_per_sample,
                    component.signed,
                    byte_order,
                )?,
            })
        })
        .collect()
}

fn direct_part1_region(
    codestream: &codestream::Codestream,
    options: &PartialDecodeOptions,
) -> Result<Region> {
    if options.tile.is_some() {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "direct selective Part 1 tile decode requires an admitted high-level raw-codestream route",
        ));
    }
    direct_part1_discard_levels(codestream, options)?;
    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    let region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: codestream.image_width(),
        height: codestream.image_height(),
    });
    if region.width == 0 || region.height == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "region",
            message: "partial decode region dimensions must be greater than zero",
        });
    }
    let end_x = region
        .x
        .checked_add(region.width)
        .ok_or_else(sample_size_overflow)?;
    let end_y = region
        .y
        .checked_add(region.height)
        .ok_or_else(sample_size_overflow)?;
    if end_x > codestream.image_width() || end_y > codestream.image_height() {
        return Err(J2kError::InvalidParameter {
            parameter: "region",
            message: "partial decode region must fit inside the image bounds",
        });
    }
    Ok(region)
}

fn direct_part1_tile_region(siz: &codestream::SizMarker, tile: TileSelection) -> Result<Region> {
    let tile_count_x = siz.tile_count_x().map_err(map_codestream_error)?;
    let tile_count_y = siz.tile_count_y().map_err(map_codestream_error)?;
    if tile.tile_x >= tile_count_x || tile.tile_y >= tile_count_y {
        return Err(J2kError::InvalidParameter {
            parameter: "tile",
            message: "requested tile is outside the codestream tile grid",
        });
    }
    let nominal_x = tile
        .tile_x
        .checked_mul(siz.tile_width)
        .and_then(|offset| siz.tile_origin_x.checked_add(offset))
        .ok_or_else(sample_size_overflow)?;
    let nominal_y = tile
        .tile_y
        .checked_mul(siz.tile_height)
        .and_then(|offset| siz.tile_origin_y.checked_add(offset))
        .ok_or_else(sample_size_overflow)?;
    let nominal_end_x = nominal_x
        .checked_add(siz.tile_width)
        .ok_or_else(sample_size_overflow)?;
    let nominal_end_y = nominal_y
        .checked_add(siz.tile_height)
        .ok_or_else(sample_size_overflow)?;
    let x0 = nominal_x.max(siz.image_origin_x);
    let y0 = nominal_y.max(siz.image_origin_y);
    let x1 = nominal_end_x.min(siz.reference_grid_width);
    let y1 = nominal_end_y.min(siz.reference_grid_height);
    let width =
        x1.checked_sub(x0)
            .filter(|width| *width != 0)
            .ok_or(J2kError::InvalidParameter {
                parameter: "tile",
                message: "requested tile does not intersect the codestream image",
            })?;
    let height =
        y1.checked_sub(y0)
            .filter(|height| *height != 0)
            .ok_or(J2kError::InvalidParameter {
                parameter: "tile",
                message: "requested tile does not intersect the codestream image",
            })?;
    Ok(Region {
        x: x0
            .checked_sub(siz.image_origin_x)
            .ok_or_else(sample_size_overflow)?,
        y: y0
            .checked_sub(siz.image_origin_y)
            .ok_or_else(sample_size_overflow)?,
        width,
        height,
    })
}

fn validate_native_multitile_partial_options(
    metadata: &Metadata,
    codestream_bytes: &[u8],
    codestream: &codestream::Codestream,
    options: &PartialDecodeOptions,
) -> Result<(Region, Vec<u16>)> {
    if !is_native_multitile_partial_profile(metadata, codestream_bytes, codestream) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "input is outside the bounded native multi-tile partial profile",
        ));
    }
    if options.target_layout != ComponentLayout::Planar {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "native multi-tile partial decode requires planar output",
        ));
    }
    if !matches!(
        options.resolution,
        ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 }
    ) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "native multi-tile partial decode supports full resolution only",
        ));
    }
    if !matches!(options.max_quality_layers, None | Some(1)) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "native multi-tile partial decode has one quality layer and does not admit truncation claims",
        ));
    }
    let component_indices = direct_part1_component_indices(codestream, &options.components)?;
    if component_indices.as_slice() != [0] {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "native multi-tile partial decode selects its sole component",
        ));
    }
    let region = match (options.region, options.tile) {
        (Some(_), Some(_)) => {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "a native partial request must select either a region or a tile, not both",
            ));
        }
        (None, Some(tile)) => direct_part1_tile_region(&codestream.siz, tile)?,
        (_, None) => direct_part1_region(codestream, options)?,
    };
    Ok((region, component_indices))
}

fn direct_part1_discard_levels(
    codestream: &codestream::Codestream,
    options: &PartialDecodeOptions,
) -> Result<u8> {
    match options.resolution {
        ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 } => Ok(0),
        ResolutionLevel::Reduced {
            discard_levels: discard_levels @ (1 | 2),
        } => {
            let coding_style = codestream.uniform_effective_coding_style().ok_or_else(|| {
                unsupported(
                    UnsupportedFeature::PartialDecodeMode,
                    "reduced subsampled selective decode requires one uniform coding style",
                )
            })?;
            if coding_style.transform != codestream::WaveletTransform::Reversible53
                || coding_style.decomposition_levels < discard_levels
                || coding_style.multiple_component_transform
            {
                return Err(unsupported(
                    UnsupportedFeature::PartialDecodeMode,
                    "reduced subsampled selective decode requires reversible 5/3 coding with at least the requested decomposition count and no MCT",
                ));
            }
            Ok(discard_levels)
        }
        ResolutionLevel::Reduced { .. } => Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "subsampled selective Part 1 component decode supports at most two discarded resolution levels",
        )),
    }
}

fn direct_part1_component_indices(
    codestream: &codestream::Codestream,
    selection: &ComponentSelection,
) -> Result<Vec<u16>> {
    match selection {
        ComponentSelection::All => Ok((0..codestream.siz.component_count()).collect()),
        ComponentSelection::Indices(indices) => {
            if indices.is_empty() {
                return Err(J2kError::InvalidParameter {
                    parameter: "components",
                    message: "component subset must contain at least one component index",
                });
            }
            let mut selected = Vec::with_capacity(indices.len());
            for index in indices {
                if *index >= codestream.siz.component_count() {
                    return Err(J2kError::InvalidParameter {
                        parameter: "components",
                        message: "component index is outside the decoded component range",
                    });
                }
                if selected.contains(index) {
                    return Err(J2kError::InvalidParameter {
                        parameter: "components",
                        message: "component subset must not contain duplicate indices",
                    });
                }
                selected.push(*index);
            }
            Ok(selected)
        }
    }
}

fn uniform_component_info(info: &ImageInfo, source_components: bool) -> Vec<ComponentInfo> {
    (0..info.components)
        .map(|component_index| ComponentInfo {
            source_component: source_components.then_some(component_index),
            width: info.width,
            height: info.height,
            x_origin: 0,
            y_origin: 0,
            horizontal_separation: 1,
            vertical_separation: 1,
            sample_format: info.sample_format,
        })
        .collect()
}

fn decoded_sample_format(decoded: &codestream::DecodedImage) -> Result<SampleFormat> {
    let byte_order = if decoded.bits_per_sample <= 8 {
        None
    } else {
        Some(SampleEndian::Little)
    };
    SampleFormat::with_byte_order(decoded.bits_per_sample, decoded.signed, byte_order)
}

/// Full decode into caller-owned buffers.
///
/// Supported non-MCT Part 1 component requests write selected planar samples
/// directly into the provided rows, including padded strides, without first
/// allocating a second full output image. Other profiles remain conservative
/// caller-owned-buffer adapters over [`decode`].
/// The bounded independent U8 plane profile described in `docs/native-planes.md`
/// and eight-component full decode always finish in private storage before
/// publishing any caller samples. See `docs/native-eight-components.md`.
///
/// Target layout is taken from [`ImageViewMut`], overriding
/// [`DecodeOptions::target_layout`] for execution. Target info must match the
/// resolved output, and each buffer needs at least `stride_bytes * height`
/// bytes. Strides are bytes; padding is outside the active sample rows.
/// Where [`decode_component_info`] resolves per-component descriptors, each
/// plane of a planar target must match its own descriptor instead, so the
/// selected components may differ in precision, signedness and sampling.
///
/// No general zero-allocation, zero-copy or atomic-on-error guarantee applies.
/// Publication behaviour depends on the selected profile; direct routes may
/// publish before a later reconstruction failure. The
/// [caller-output guide](https://github.com/emuella/emuella-j2k/blob/main/docs/caller-owned-output.md)
/// executes a supported discovery/sizing/padded-output sequence.
///
/// # Errors
/// Invalid target declarations/agreement return [`J2kError::InvalidParameter`];
/// insufficient byte capacity returns [`J2kError::BufferTooSmall`]. Input,
/// request admission and reconstruction failures retain their structured errors.
/// Error precedence for multiple defects is not guaranteed.
pub fn decode_into(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &DecodeOptions,
) -> Result<()> {
    let mut workspace = Part1DecodeWorkspace::new();
    decode_into_with_workspace(input, target, options, &mut workspace)
}

/// Full decode into caller-owned buffers with reusable selective Part 1
/// reconstruction scratch.
///
/// Profiles that do not use the direct Part 1 component route retain their
/// existing behavior and leave this workspace unused.
pub fn decode_into_with_workspace(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &DecodeOptions,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<()> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    validate_image_view_mut(target)?;

    let mut owned_options = options.clone();
    owned_options.target_layout = match target {
        ImageViewMut::Planar { .. } => ComponentLayout::Planar,
        ImageViewMut::Interleaved { .. } => ComponentLayout::Interleaved,
    };
    // One inspection, and so at most one general Part 1 admission, serves
    // the shape, the route choice and the decode.
    let (metadata, mut general) = inspect_full_decode_request(input, &owned_options)?;
    let expected_shape = match established_decode_shape(input, &metadata, &owned_options, &general)
    {
        // The same fallback as the full decode.
        Err(refusal) if general_presentation_fallback(&refusal, &owned_options) => {
            let Some(plan) =
                general_presentation::for_request(input, &metadata, &owned_options, general)?
            else {
                return Err(refusal);
            };
            if plan.has_mixed_formats() {
                return Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "caller-owned output requires one sample format across the rendered channels",
                ));
            }
            validate_decode_target(
                &plan.shape(owned_options.target_layout).image_info()?,
                target,
            )?;
            let decoded = plan.decode(&owned_options)?;
            return copy_image_into_target(&decoded, target);
        }
        result => result?,
    };
    let expected_info = expected_shape.image_info()?;
    // Planes of the general Part 1 path follow their own component
    // descriptors, which may differ in grid and sample format.
    let general_planes = matches!(target, ImageViewMut::Planar { .. })
        && general_part1_serves_full_decode(input, &metadata, &owned_options, &general)?;
    let native_component_info = if general_planes {
        Some(part1_component_info(
            served_general_part1_codestream(input, &metadata, &general)?,
            &owned_options.requested_components,
            None,
        )?)
    } else {
        refuse_mixed_format_caller_output(input, &metadata, &owned_options)?;
        validate_htj2k_native_component_grid_request(input, &metadata, &owned_options)?
    };
    if let Some(component_info) = &native_component_info {
        validate_decode_target_components(&expected_info, component_info, target)?;
    } else {
        validate_decode_target(&expected_info, target)?;
    }
    if decode_part1_components_into_direct(input, &metadata, target, &owned_options, workspace)? {
        return Ok(());
    }
    #[cfg(feature = "std")]
    let start: DecodeStart = None;
    #[cfg(not(feature = "std"))]
    let start = ();
    let (decoded, route) =
        decode_established_routes(input, &metadata, &owned_options, &mut general, None, start)?;
    if general_planes && route != DecodeRoute::GeneralPart1 {
        return Err(J2kError::InternalInvariant {
            message: "caller-owned general Part 1 planes were decoded by another route".into(),
        });
    }
    if native_component_info.is_some() {
        return copy_native_component_image_into_target(&decoded, target);
    }
    copy_image_into_target(&decoded, target)
}

/// Caller-owned targets that do not follow per-component descriptors take one
/// sample format, so such a raw codestream component request whose selected
/// components differ in precision or signedness is refused before any decode. Inspection leaves `Metadata::image` unset only
/// when the codestream's components differ.
fn refuse_mixed_format_caller_output(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if metadata.image.is_some()
        || metadata.format != InputFormat::J2kCodestream
        || options.mode != DecodeMode::Components
    {
        return Ok(());
    }
    let indices =
        requested_codestream_component_indices(input, metadata, &options.requested_components)?;
    let info = part1_component_info(input, &ComponentSelection::Indices(indices), None)?;
    if info
        .windows(2)
        .any(|pair| pair[0].sample_format != pair[1].sample_format)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "caller-owned output requires one sample format across the selected components",
        ));
    }
    Ok(())
}

fn decode_part1_components_into_direct(
    input: &[u8],
    metadata: &Metadata,
    target: &mut ImageViewMut<'_>,
    options: &DecodeOptions,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<bool> {
    if options.mode != DecodeMode::Components {
        return Ok(false);
    }
    let ImageViewMut::Planar { planes, .. } = target else {
        return Ok(false);
    };
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(false);
    };
    if !is_direct_selective_part1_component_profile(codestream_bytes) {
        return Ok(false);
    }
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    // Eight-component full output publishes only after every band succeeds.
    // This changes publication, not the existing codestream admission rules.
    if parsed.siz.component_count() == 8
        || native_planes::is_atomic_profile(codestream_bytes, &parsed)
    {
        return Ok(false);
    }
    if codestream::is_supported_part1_native_subsampled_component_profile(&parsed) {
        return Ok(false);
    }
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|coding_style| {
            coding_style.multiple_component_transform
                && !codestream::is_supported_part1_selective_reversible_mct_region_profile(&parsed)
        })
    {
        return Ok(false);
    }
    let component_indices = requested_component_indices(metadata, &options.requested_components)?;
    let mut output_planes = planes
        .iter_mut()
        .map(|plane| codestream::ComponentPlaneMut {
            samples: &mut *plane.samples,
            stride_bytes: plane.stride_bytes,
        })
        .collect::<Vec<_>>();
    codestream::decode_part1_component_request_into_with_workspace(
        codestream_bytes,
        codestream::Part1ComponentDecodeRequest {
            component_indices: &component_indices,
            region: codestream::TileRegionRequest {
                x: 0,
                y: 0,
                width: parsed.image_width(),
                height: parsed.image_height(),
            },
            discard_levels: 0,
            max_layers: options.max_quality_layers,
        },
        &mut output_planes,
        &mut workspace.codestream,
    )
    .map_err(map_codestream_error)?;
    Ok(true)
}

/// Scoped partial decode that owns its returned buffers.
///
/// Admitted direct Part 1 profiles execute their selected packet/code-block and
/// synthesis work into the requested output geometry. Other supported inputs
/// retain the compatibility full-decode-and-crop route. Raw Part 1 codestreams
/// accepted by the general Part 1 admission serve, through the general path,
/// any component request that every profile-scoped route refuses as
/// unsupported: the whole image, a region or a tile, at full or reduced
/// resolution, with or without a quality-layer limit.
pub fn decode_partial(input: &[u8], options: &PartialDecodeOptions) -> Result<Image> {
    decode_partial_routed(input, options).map(|(image, _)| image)
}

/// Whether the general Part 1 path serves a partial request, checking that
/// its description agrees with the image. Tests of the native HTJ2K routes
/// use it to separate the neighbours that the general path now serves from
/// those that every route still refuses.
#[cfg(test)]
fn general_part1_serves_partial(input: &[u8], options: &PartialDecodeOptions) -> bool {
    let Ok((image, route)) = decode_partial_routed(input, options) else {
        return false;
    };
    assert_eq!(route, DecodeRoute::GeneralPart1, "{options:?}");
    assert_eq!(decode_partial_info(input, options).unwrap(), image.info);
    true
}

/// Whether the general Part 1 path serves a whole-image request, checking
/// that the decoded shape agrees with the image. Tests of the native HTJ2K
/// routes use it as [`general_part1_serves_partial`] is used for partial
/// requests.
#[cfg(test)]
fn general_part1_serves_decode(input: &[u8], options: &DecodeOptions) -> bool {
    let Ok((image, route)) = decode_with_route(input, options) else {
        return false;
    };
    assert_eq!(route, DecodeRoute::GeneralPart1, "{options:?}");
    let shape = decode_shape(input, options).unwrap();
    assert_eq!(shape.image_info().unwrap(), image.info);
    true
}

/// Assert that the general presentation renders an input that the
/// profile-scoped rendered routes refuse, a raw codestream or a JP2 file
/// without palette, mapping or channel definitions: the image is the
/// component-mode image of the codestream, labelled greyscale or RGB, and
/// its shape agrees.
#[cfg(test)]
fn assert_general_presentation_renders(input: &[u8]) {
    let rendered = DecodeOptions::default();
    assert!(general_part1_serves_decode(input, &rendered));
    let image = decode(input, &rendered).unwrap();
    let codestream = if input.starts_with(&[0xff, 0x4f]) {
        input
    } else {
        container::parse(input)
            .unwrap()
            .primary_codestream(input)
            .unwrap()
            .unwrap()
    };
    let components = decode(
        codestream,
        &rendered.clone().with_mode(DecodeMode::Components),
    )
    .unwrap();
    assert_eq!(image.data, components.data);
    assert_eq!(image.info.sample_format, components.info.sample_format);
    assert_eq!(
        image.info.color_model,
        match image.info.components {
            1 => ColorModel::Grayscale,
            _ => ColorModel::Rgb,
        }
    );
}

/// Whether the general Part 1 path admits a partial request from its headers
/// but refuses its damaged data with a typed error. The headers describe the
/// request, so only decoding can find the damage.
#[cfg(test)]
fn general_part1_refuses_partial_data(input: &[u8], options: &PartialDecodeOptions) -> bool {
    decode_partial_info(input, options).is_ok()
        && matches!(
            decode_partial(input, options),
            Err(J2kError::InvalidInput { .. })
        )
}

/// [`general_part1_refuses_partial_data`] for whole-image requests.
#[cfg(test)]
fn general_part1_refuses_decode_data(input: &[u8], options: &DecodeOptions) -> bool {
    decode_shape(input, options).is_ok()
        && matches!(decode(input, options), Err(J2kError::InvalidInput { .. }))
}

/// [`decode_partial`] that also names the route that produced the image:
/// [`DecodeRoute::GeneralPart1`] for the general Part 1 path and
/// [`DecodeRoute::ProfileScoped`] for every other partial route.
fn decode_partial_routed(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<(Image, DecodeRoute)> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }

    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;

    #[cfg(feature = "std")]
    if let Some(image) = decode_partial_ht_routes(input, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    #[cfg(feature = "std")]
    if options.region.is_some() && is_lossy_ht_u16_greyscale_source(input)? {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "lossy HT spatial regions require raw planar component zero, no tile or layer limit, and zero through two discarded levels",
        ));
    }
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    // Only requests that every profile-scoped route refuses as unsupported
    // reach the general path, so a request served before keeps its route and
    // output.
    match decode_partial_profile_scoped(input, &metadata, options) {
        Err(refusal) if general_part1_partial_fallback(&refusal) => {
            decode_general_part1_partial(input, &metadata, options, general)?
                .map(|image| (image, DecodeRoute::GeneralPart1))
                .ok_or(refusal)
        }
        result => result,
    }
}

/// The HTJ2K partial routes that [`decode_partial`] tries first, in order.
#[cfg(feature = "std")]
fn decode_partial_ht_routes(input: &[u8], options: &PartialDecodeOptions) -> Result<Option<Image>> {
    if let Some(image) = ht_roi::decode(input, options)? {
        return Ok(Some(image));
    }
    if let Some(image) = decode_owned_lossy_ht_spatial_region(input, options)? {
        return Ok(Some(image));
    }
    if let Some(image) = decode_owned_htj2k_reduced_component(input, options)? {
        return Ok(Some(image));
    }
    decode_owned_htj2k_codestream_component_zero(input, options)
}

/// The Part 1 profile-scoped partial routes, in order, ending with the
/// full-decode-then-crop compatibility route.
fn decode_partial_profile_scoped(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<(Image, DecodeRoute)> {
    validate_partial_quality_layer_profile(input, metadata, options)?;
    if let Some(image) =
        decode_owned_part1_p0_08_heterogeneous_reversible(input, metadata, options)?
    {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_owned_part1_p0_07_progression_change(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_owned_part1_reduced_reversible_mct(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_owned_part1_reduced_irreversible_mct(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) =
        decode_owned_part1_reduced_heterogeneous_irreversible(input, metadata, options)?
    {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_owned_part1_reduced_roi_irreversible(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    // Every route above reconstructs component zero alone or returns
    // components before the inverse component transformation; the routes below
    // can apply it, so a codestream-domain request that the transformation
    // reaches is refused here, leaving it to the general Part 1 path.
    if codestream_domain_reaches_component_transform(input, metadata, options)? {
        return Err(codestream_domain_refusal());
    }
    if let Some(image) = decode_owned_selective_part1_discard(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if let Some(image) = decode_owned_selective_part1_partial(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    if options.max_quality_layers.is_some() {
        return Err(quality_layer_route_refusal());
    }
    if let Some(image) = decode_owned_multitile_partial_region(input, metadata, options)? {
        return Ok((image, DecodeRoute::ProfileScoped));
    }
    refuse_unrouted_native_subsampled_partial(input, metadata)?;
    let selective_component_profile = options.tile.is_none()
        && options.resolution == ResolutionLevel::Full
        && primary_part1_codestream_bytes(input, metadata)?
            .is_some_and(is_direct_selective_part1_component_profile);
    if selective_component_profile {
        validate_partial_options_without_support(metadata, options)?;
    } else {
        validate_partial_options(input, metadata, options)?;
    }
    let region = partial_output_region(metadata, options)?;
    let component_indices = partial_component_indices(metadata, &options.components)?;
    let decode_options = compatibility_crop_decode_options(metadata, options);
    let (decoded, _) =
        decode_impl_routed_with(input, &decode_options, None, GeneralPresentation::Excluded)?;
    apply_partial_selection(
        decoded,
        region,
        &component_indices,
        &options.components,
        options.target_layout,
    )
    .map(|image| (image, DecodeRoute::ProfileScoped))
}

/// The refusal of a quality-layer limit that no profile-scoped partial route
/// before the multi-tile region route and the compatibility crop admitted.
fn quality_layer_route_refusal() -> J2kError {
    unsupported(
        UnsupportedFeature::PartialDecodeMode,
        "maximum quality-layer selection requires an admitted non-MCT Part 1 component request",
    )
}

/// Refuse a native subsampled request that no direct partial route served:
/// the compatibility crop's whole-image output cannot represent it.
fn refuse_unrouted_native_subsampled_partial(input: &[u8], metadata: &Metadata) -> Result<()> {
    if let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? {
        let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
        if codestream::is_supported_part1_native_subsampled_component_profile(&parsed) {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "native subsampled component requests must use an admitted direct partial route",
            ));
        }
    }
    Ok(())
}

/// The whole-image request that the compatibility crop decodes before it
/// crops. It reconstructs the full image, so the caller's budget also applies
/// to that full decode.
fn compatibility_crop_decode_options(
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> DecodeOptions {
    let mode = match metadata.format {
        InputFormat::Jp2 | InputFormat::J2kCodestream => DecodeMode::Components,
        _ => DecodeMode::Rendered,
    };
    DecodeOptions {
        mode,
        requested_components: ComponentSelection::All,
        target_layout: ComponentLayout::Planar,
        limits: options.limits,
        ..DecodeOptions::default()
    }
}

/// Refuse, as the compatibility crop's whole-image decode does, a JP2 file
/// whose codestream only the general Part 1 component path decodes: partial
/// requests for JP2 files keep their established refusals, so the
/// description of such a request refuses it with the decode's error.
fn refuse_general_only_jp2_crop(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<()> {
    if metadata.format != InputFormat::Jp2 {
        return Ok(());
    }
    let decode_options = compatibility_crop_decode_options(metadata, options);
    if general_part1_serves_full_decode(input, metadata, &decode_options, general)? {
        require_supported_metadata(metadata)?;
        return Err(native_decode_unsupported(metadata, &decode_options));
    }
    Ok(())
}

/// Whether a refusal from the profile-scoped partial routes gives way to the
/// general Part 1 path. Only typed unsupported-request refusals do; invalid
/// parameters keep their own errors.
fn general_part1_partial_fallback(refusal: &J2kError) -> bool {
    matches!(refusal, J2kError::Unsupported { .. })
}

/// Whether a codestream-domain request selects a component that the multiple
/// component transformation couples (ISO/IEC 15444-1 Annex G: components zero
/// to two) in a codestream whose tiles signal it, so that the codestream and
/// image domains differ.
///
/// Inputs without a Part 1 codestream are treated as reaching the transform,
/// so a codestream-domain request for their first three components is served
/// only by a route that runs before this check.
fn codestream_domain_reaches_component_transform(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<bool> {
    if options.component_domain == ComponentDomain::Image {
        return Ok(false);
    }
    let coupled = match &options.components {
        ComponentSelection::All => true,
        ComponentSelection::Indices(indices) => indices.iter().any(|index| *index < 3),
    };
    if !coupled
        || metadata
            .image
            .as_ref()
            .is_some_and(|image| image.components < 3)
    {
        return Ok(false);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(true);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if parsed.siz.component_count() < 3 {
        return Ok(false);
    }
    codestream::signals_component_transform(codestream_bytes, &parsed).map_err(map_codestream_error)
}

fn codestream_domain_refusal() -> J2kError {
    unsupported(
        UnsupportedFeature::PartialDecodeMode,
        "codestream-domain components under a component transform require a route that returns them before the inverse transform",
    )
}

/// A component request that the general Part 1 path serves: a region, a
/// tile or the whole image, at full or reduced resolution, with an optional
/// quality-layer limit.
struct GeneralPart1Partial {
    codestream: codestream::Codestream,
    admission: codestream::GeneralPart1Admission,
    indices: Vec<u16>,
    discard_levels: u8,
    before_component_transform: bool,
    max_layers: Option<u16>,
    /// The full-resolution area, absolute on the reference grid, or `None`
    /// for the whole image area, so that the decode reads every tile and
    /// damaged packet data anywhere fails closed, as a whole-image decode
    /// does.
    region: Option<codestream::geometry::ReferenceGridRect>,
    info: ImageInfo,
    component_info: Vec<ComponentInfo>,
}

impl GeneralPart1Partial {
    fn request(&self) -> codestream::GeneralPart1Request<'_> {
        codestream::GeneralPart1Request {
            components: Some(&self.indices),
            max_layers: self.max_layers,
            discard_levels: self.discard_levels,
            before_component_transform: self.before_component_transform,
            region: self.region,
        }
    }
}

/// The full-resolution image-relative area a general Part 1 request decodes,
/// or `None` when its region or tile is not one the request validation would
/// accept: a region and a tile together, an empty region or one outside the
/// image, or a tile outside the SIZ tile grid. Those keep the refusal that
/// sent the request here.
fn general_part1_request_region(
    codestream: &codestream::Codestream,
    options: &PartialDecodeOptions,
) -> Option<Region> {
    let image = Region {
        x: 0,
        y: 0,
        width: codestream.image_width(),
        height: codestream.image_height(),
    };
    match (options.region, options.tile) {
        (None, None) => Some(image),
        (Some(region), None) => {
            let inside = region.width != 0
                && region.height != 0
                && region
                    .x
                    .checked_add(region.width)
                    .is_some_and(|end| end <= image.width)
                && region
                    .y
                    .checked_add(region.height)
                    .is_some_and(|end| end <= image.height);
            inside.then_some(region)
        }
        // A tile is its intersection with the image area (B-7 to B-10).
        (None, Some(tile)) => codestream::tile_regions(codestream)
            .ok()?
            .into_iter()
            .find(|candidate| candidate.tile_x == tile.tile_x && candidate.tile_y == tile.tile_y)
            .map(|candidate| Region {
                x: candidate.x,
                y: candidate.y,
                width: candidate.width,
                height: candidate.height,
            }),
        (Some(_), Some(_)) => None,
    }
}

/// Whether `[ceil(start / (separation * 2^levels)), ceil(end / (separation *
/// 2^levels)))` is empty: the projection of one region edge pair onto a
/// component grid at a reduced resolution (B-2, B-14).
fn reduced_span_is_empty(start: u32, end: u32, separation: u8, levels: u8) -> bool {
    let divisor = u64::from(separation) << u32::from(levels.min(32));
    u64::from(start).div_ceil(divisor) >= u64::from(end).div_ceil(divisor)
}

/// Plan a partial request for a raw codestream that the general Part 1
/// admission accepts, or `None` when the request is outside the general
/// partial service: an input the admission refuses, or a region or tile that
/// [`general_part1_request_region`] does not accept.
///
/// A region or tile is decoded from the tiles and code-blocks it needs. A
/// reduction may discard at most the fewest decomposition levels among the
/// selected tile-components (ISO/IEC 15444-1 B.5). Output geometry projects
/// the full-resolution area onto every component's own grid with the
/// ceiling divisions of B-2 and B-14.
fn plan_general_part1_partial(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
    general: GeneralPart1Inspection,
) -> Result<Option<GeneralPart1Partial>> {
    if !general_part1_serves_format(metadata, &general) || options.max_quality_layers == Some(0) {
        return Ok(None);
    }
    let Some((parsed, admission)) = general.into_admitted(input)? else {
        return Ok(None);
    };
    let Some(image) = general_part1_request_region(&parsed, options) else {
        return Ok(None);
    };
    let indices = requested_codestream_component_indices(input, metadata, &options.components)?;
    let discard_levels = match options.resolution {
        ResolutionLevel::Full => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    let before_component_transform = options.component_domain == ComponentDomain::Codestream;
    let request = codestream::GeneralPart1Request {
        components: Some(&indices),
        discard_levels,
        before_component_transform,
        ..codestream::GeneralPart1Request::default()
    };
    let levels =
        codestream::general_part1_decomposition_levels(input, &parsed, &admission, request)
            .map_err(map_codestream_error)?;
    if discard_levels > levels {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "a reduction cannot discard more levels than the fewest decomposition levels of the selected tile-components",
        ));
    }
    if before_component_transform
        && indices.iter().any(|index| matches!(index, 1 | 2))
        && codestream::signals_component_transform(input, &parsed).map_err(map_codestream_error)?
    {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "codestream-domain components one and two under a component transform are not provided",
        ));
    }
    let region = codestream::geometry::ReferenceGridRect::from_image_relative(
        parsed
            .siz
            .image_reference_rect()
            .map_err(map_codestream_error)?,
        image.x,
        image.y,
        image.width,
        image.height,
    )
    .map_err(map_codestream_error)?;
    // The region must hold a sample of the unit grid and of every selected
    // component at the requested resolution (B-2, B-14).
    let separations = core::iter::once((1, 1)).chain(indices.iter().filter_map(|index| {
        parsed
            .siz
            .components
            .get(usize::from(*index))
            .map(|component| {
                (
                    component.horizontal_separation,
                    component.vertical_separation,
                )
            })
    }));
    for (horizontal, vertical) in separations {
        if reduced_span_is_empty(region.x0(), region.x1(), horizontal, discard_levels)
            || reduced_span_is_empty(region.y0(), region.y1(), vertical, discard_levels)
        {
            return Err(J2kError::InvalidParameter {
                parameter: if options.tile.is_some() {
                    "tile"
                } else {
                    "region"
                },
                message: "partial decode region has no sample of a selected component at the requested resolution",
            });
        }
    }
    let component_info = part1_component_info_at_resolution(
        input,
        &ComponentSelection::Indices(indices.clone()),
        Some(image),
        discard_levels,
    )?;
    let first = component_info.first().ok_or_else(sample_size_overflow)?;
    if options.target_layout == ComponentLayout::Interleaved
        && component_info.iter().any(|component| {
            component.width != first.width
                || component.height != first.height
                || component.sample_format != first.sample_format
        })
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "interleaved output requires every selected component to share one grid and sample format",
        ));
    }
    let reduced = reduced_part1_region(&parsed.siz, image, discard_levels)?;
    let whole_image = image.x == 0
        && image.y == 0
        && image.width == parsed.image_width()
        && image.height == parsed.image_height();
    let count = u16::try_from(indices.len()).map_err(|_| sample_size_overflow())?;
    let info = ImageInfo::new(
        reduced.width,
        reduced.height,
        count,
        first.sample_format,
        component_decode_color_model(&options.components, count),
        options.target_layout,
    )?;
    Ok(Some(GeneralPart1Partial {
        codestream: parsed,
        admission,
        indices,
        discard_levels,
        before_component_transform,
        max_layers: options.max_quality_layers,
        region: (!whole_image).then_some(region),
        info,
        component_info,
    }))
}

/// Serve a partial request through the general Part 1 path, or `None` when
/// [`plan_general_part1_partial`] leaves it outside the general service.
fn decode_general_part1_partial(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
    general: GeneralPart1Inspection,
) -> Result<Option<Image>> {
    let Some(plan) = plan_general_part1_partial(input, metadata, options, general)? else {
        return Ok(None);
    };
    decode_general_part1_plan(input, plan, options).map(Some)
}

/// Decode a planned general Part 1 partial request, checking the image
/// against its planned description.
fn decode_general_part1_plan(
    input: &[u8],
    plan: GeneralPart1Partial,
    options: &PartialDecodeOptions,
) -> Result<Image> {
    let decoded = codestream::decode_general_part1_request(
        input,
        &plan.codestream,
        &plan.admission,
        plan.request(),
    )
    .map_err(map_codestream_error)?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    let image = decoded_baseline_to_image_with_component_info(
        decoded,
        &decode_options,
        Some(plan.component_info),
    )?;
    if image.info != plan.info {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "general Part 1 partial output disagrees with its planned description",
        ));
    }
    Ok(image)
}

fn is_p0_08_output_request(options: &PartialDecodeOptions) -> bool {
    options.region.is_none()
        && options.tile.is_none()
        && options.resolution == ResolutionLevel::Reduced { discard_levels: 5 }
        && matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

fn decode_owned_part1_p0_08_heterogeneous_reversible(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    if !is_p0_08_output_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_08_heterogeneous_reversible_component_profile(
        codestream_bytes,
        &parsed,
        5,
    ) {
        return Ok(None);
    }
    let decoded =
        codestream::decode_part1_p0_08_heterogeneous_reversible_component_zero(codestream_bytes, 5)
            .map_err(map_codestream_error)?;
    let component_info =
        part1_component_info_at_resolution(codestream_bytes, &options.components, None, 5)?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn is_p0_07_output_request(options: &PartialDecodeOptions) -> bool {
    options.region
        == Some(Region {
            x: 0,
            y: 0,
            width: 128,
            height: 128,
        })
        && options.tile.is_none()
        && options.resolution == ResolutionLevel::Full
        && matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

fn decode_owned_part1_p0_07_progression_change(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    if !is_p0_07_output_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_07_progression_change_component_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let decoded =
        codestream::decode_part1_p0_07_progression_change_component_zero(codestream_bytes)
            .map_err(map_codestream_error)?;
    let component_info =
        part1_component_info(codestream_bytes, &options.components, options.region)?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn decode_owned_part1_reduced_reversible_mct(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    if options.region.is_some()
        || options.tile.is_some()
        || options.target_layout != ComponentLayout::Planar
        || options.max_quality_layers.is_some()
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_reduced_reversible_mct_component_profile(
        codestream_bytes,
        &parsed,
        discard_levels,
    ) {
        return Ok(None);
    }
    let component_indices = partial_component_indices(metadata, &options.components)?;
    let decoded = codestream::decode_part1_reduced_reversible_mct_components_selected(
        codestream_bytes,
        &component_indices,
        discard_levels,
    )
    .map_err(map_codestream_error)?;
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        options.region,
        discard_levels,
    )?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn decode_owned_part1_reduced_irreversible_mct(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    if options.region.is_some()
        || options.tile.is_some()
        || options.target_layout != ComponentLayout::Planar
        || options.max_quality_layers.is_some()
        || !matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_reduced_irreversible_mct_component_profile(
        codestream_bytes,
        &parsed,
        discard_levels,
    ) {
        return Ok(None);
    }
    let decoded = codestream::decode_part1_reduced_irreversible_mct_component_zero(
        codestream_bytes,
        discard_levels,
    )
    .map_err(map_codestream_error)?;
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        None,
        discard_levels,
    )?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn decode_owned_part1_reduced_heterogeneous_irreversible(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    if options.region.is_some()
        || options.tile.is_some()
        || options.target_layout != ComponentLayout::Planar
        || options.max_quality_layers.is_some()
        || !matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_reduced_heterogeneous_irreversible_component_profile(
        codestream_bytes,
        &parsed,
        discard_levels,
    ) {
        return Ok(None);
    }
    let decoded = codestream::decode_part1_reduced_heterogeneous_irreversible_component_zero(
        codestream_bytes,
        discard_levels,
    )
    .map_err(map_codestream_error)?;
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        None,
        discard_levels,
    )?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn decode_owned_part1_reduced_roi_irreversible(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    if options.region.is_some()
        || options.tile.is_some()
        || options.target_layout != ComponentLayout::Planar
        || options.max_quality_layers.is_some()
        || !matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_reduced_roi_irreversible_component_profile(
        codestream_bytes,
        &parsed,
        discard_levels,
    ) {
        return Ok(None);
    }
    let decoded = codestream::decode_part1_reduced_roi_irreversible_component_zero(
        codestream_bytes,
        discard_levels,
    )
    .map_err(map_codestream_error)?;
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        None,
        discard_levels,
    )?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

/// Resolve the exact output image description for a partial decode request
/// without allocating image samples.
///
/// This is the partial-decode counterpart to [`decode_shape`]. Its dimensions
/// describe the requested reference-grid envelope. For planar component mode,
/// callers must use [`decode_partial_component_info`] to allocate each plane
/// when selected components may have unequal native geometry or sample format.
pub fn decode_partial_info(input: &[u8], options: &PartialDecodeOptions) -> Result<ImageInfo> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;
    partial_decode_target_info(input, options)
}

/// Resolve exact native plane descriptors for a planar partial component
/// request without allocating sample storage.
///
/// `PartialDecodeOptions::region` remains a full-resolution image-relative
/// reference-grid rectangle. Each returned descriptor is its checked mapping
/// to the selected component's native grid. Callers must allocate every plane
/// from its own descriptor rather than treating [`decode_partial_info`] as a
/// common component canvas.
pub fn decode_partial_component_info(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Vec<ComponentInfo>> {
    if options.target_layout != ComponentLayout::Planar {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "native component descriptors require planar output",
        ));
    }
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;
    #[cfg(feature = "std")]
    {
        if let Some((_, _, component_info)) = ht_roi::prepare(input, options)? {
            return Ok(component_info);
        }
        if let Some((_, _, component_info)) =
            prepare_lossy_ht_spatial_region_target(input, options)?
        {
            return Ok(component_info);
        }
        if let Some((_, _, component_info)) =
            prepare_htj2k_reduced_component_target(input, options)?
        {
            return Ok(component_info);
        }
        if let Some((_, _, component_info)) =
            prepare_htj2k_codestream_component_zero_target(input, options)?
        {
            return Ok(component_info);
        }
        if options.region.is_some() && is_lossy_ht_u16_greyscale_source(input)? {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "lossy HT spatial regions require raw planar component zero, no tile or layer limit, and zero through two discarded levels",
            ));
        }
    }
    if options.component_domain == ComponentDomain::Codestream {
        let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
        if codestream_domain_reaches_component_transform(input, &metadata, options)? {
            return plan_general_part1_partial(input, &metadata, options, general)?
                .map(|plan| plan.component_info)
                .ok_or_else(codestream_domain_refusal);
        }
    }
    match prepare_part1_decode(input, options) {
        Ok(prepared) => Ok(prepared.component_info),
        // Describe the general path's planes only when it is the path that
        // serves the request.
        Err(refusal) if general_part1_partial_fallback(&refusal) => {
            match partial_decode_target(input, options) {
                Ok(PartialTarget::General(general)) => Ok(general.plan.component_info),
                Ok(PartialTarget::Profile(info)) => {
                    match component_zero_route_component_info(input, options, &info)? {
                        Some(component_info) => Ok(component_info),
                        None => selective_part1_discard_component_info(input, options, &info)?
                            .ok_or(refusal),
                    }
                }
                Ok(PartialTarget::CompatibilityCrop(info)) => {
                    compatibility_crop_component_info(input, options, &info)?.ok_or(refusal)
                }
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// The plane descriptors of the P0.08 and P0.07 component-zero routes of
/// [`decode_partial_profile_scoped`] when one of them serves `options` and
/// `info` is its image description, as those routes derive them. Both come
/// before every other profile-scoped route, in this order, so a route whose
/// description resolves serves the request.
fn component_zero_route_component_info(
    input: &[u8],
    options: &PartialDecodeOptions,
    info: &ImageInfo,
) -> Result<Option<Vec<ComponentInfo>>> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, &metadata)? else {
        return Ok(None);
    };
    if let Some(p0_08) = p0_08_heterogeneous_reversible_target_info(input, &metadata, options)? {
        return Ok((p0_08 == *info)
            .then(|| {
                part1_component_info_at_resolution(codestream_bytes, &options.components, None, 5)
            })
            .transpose()?);
    }
    if let Some(p0_07) = p0_07_progression_change_target_info(input, &metadata, options)? {
        return Ok((p0_07 == *info)
            .then(|| part1_component_info(codestream_bytes, &options.components, options.region))
            .transpose()?);
    }
    Ok(None)
}

/// The plane descriptors of [`decode_owned_selective_part1_discard`] when it
/// is the profile-scoped route that serves `options` and `info` is its image
/// description, as the route itself derives them. Multi-tile windows that
/// the prepared Part 1 route refuses reach this route.
fn selective_part1_discard_component_info(
    input: &[u8],
    options: &PartialDecodeOptions,
    info: &ImageInfo,
) -> Result<Option<Vec<ComponentInfo>>> {
    let metadata = inspect(input, &InspectOptions::default())?;
    if p0_08_heterogeneous_reversible_target_info(input, &metadata, options)?.is_some()
        || p0_07_progression_change_target_info(input, &metadata, options)?.is_some()
        || selective_part1_discard_target_info(input, &metadata, options)?.as_ref() != Some(info)
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, &metadata)? else {
        return Ok(None);
    };
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial discard decode requires image dimensions",
        )
    })?;
    let source_region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    });
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        Some(source_region),
        discard_levels,
    )?;
    Ok(component_info
        .iter()
        .all(|component| component.width == info.width && component.height == info.height)
        .then_some(component_info))
}

/// The plane descriptors of the compatibility crop of
/// [`decode_partial_profile_scoped`] when it serves `options` and `info` is
/// its image description. The crop keeps the whole-image decode's descriptor
/// of each selected component, sized to the region and moved by its offset.
/// The whole-image decode routes describe their planes either from the
/// codestream (B.2) or uniformly from the decoded image, so the descriptors
/// are known without decoding only where both agree: every component on the
/// reference grid at separation one from the origin, in the decode's single
/// sample format. Elsewhere this returns `None`.
fn compatibility_crop_component_info(
    input: &[u8],
    options: &PartialDecodeOptions,
    info: &ImageInfo,
) -> Result<Option<Vec<ComponentInfo>>> {
    let decode_options =
        compatibility_crop_decode_options(&inspect(input, &InspectOptions::default())?, options);
    if decode_options.mode != DecodeMode::Components {
        return Ok(None);
    }
    let (metadata, general) = inspect_full_decode_request(input, &decode_options)?;
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, &metadata)? else {
        return Ok(None);
    };
    let shape = established_decode_shape(input, &metadata, &decode_options, &general)?;
    let whole = part1_component_info(codestream_bytes, &ComponentSelection::All, None)?;
    let uniform = whole.len() == usize::from(shape.output_components)
        && shape.sample_format == info.sample_format
        && whole.iter().all(|component| {
            component.x_origin == 0
                && component.y_origin == 0
                && component.width == shape.width
                && component.height == shape.height
                && component.horizontal_separation == 1
                && component.vertical_separation == 1
                && component.sample_format == shape.sample_format
        });
    let region = partial_output_region(&metadata, options)?;
    if !uniform || (region.width, region.height) != (info.width, info.height) {
        return Ok(None);
    }
    partial_component_indices(&metadata, &options.components)?
        .iter()
        .map(|component_index| {
            let mut component = whole
                .get(usize::from(*component_index))
                .cloned()
                .ok_or_else(sample_size_overflow)?;
            component.width = region.width;
            component.height = region.height;
            component.x_origin = region.x;
            component.y_origin = region.y;
            Ok(component)
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

#[cfg(feature = "std")]
fn is_lossy_ht_spatial_region_request(options: &PartialDecodeOptions) -> bool {
    options.region.is_some()
        && options.tile.is_none()
        && matches!(
            options.resolution,
            ResolutionLevel::Full
                | ResolutionLevel::Reduced {
                    discard_levels: 0..=2
                }
        )
        && matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

#[cfg(feature = "std")]
fn is_lossy_ht_u16_greyscale_source(input: &[u8]) -> Result<bool> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let Some(codestream_bytes) = primary_htj2k_codestream_bytes(input, &metadata)? else {
        return Ok(false);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    Ok(codestream::ht_lossy::is_profile(codestream_bytes, &parsed)
        && parsed.siz.component_count() == 1
        && parsed.siz.components.first().is_some_and(|component| {
            component.bits_per_sample == 16
                && !component.signed
                && component.horizontal_separation == 1
                && component.vertical_separation == 1
        }))
}

#[cfg(feature = "std")]
fn prepare_lossy_ht_spatial_region_target<'a>(
    input: &'a [u8],
    options: &PartialDecodeOptions,
) -> Result<
    Option<(
        codestream::ht_lossy::PreparedLossyHtSpatialRegion<'a>,
        ImageInfo,
        Vec<ComponentInfo>,
    )>,
> {
    if !is_lossy_ht_spatial_region_request(options) || !input.starts_with(&[0xff, 0x4f]) {
        return Ok(None);
    }
    let parsed = codestream::parse(input).map_err(map_codestream_error)?;
    if !codestream::ht_lossy::is_profile(input, &parsed) {
        return Ok(None);
    }
    let region = options.region.ok_or_else(sample_size_overflow)?;
    let discard_levels = match options.resolution {
        ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 } => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    let prepared = codestream::ht_lossy::prepare_lossy_ht_spatial_region(
        input,
        codestream::ht_lossy::LossyHtSpatialRegionRequest::new(
            codestream::TileRegionRequest {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            },
            discard_levels,
        ),
    )
    .map_err(map_codestream_error)?;
    let projected = prepared.projected_region();
    let sample_format = SampleFormat::with_byte_order(
        prepared.bits_per_sample(),
        prepared.signed(),
        Some(SampleEndian::Little),
    )?;
    let info = ImageInfo::new(
        projected.width,
        projected.height,
        1,
        sample_format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )?;
    let component_info = alloc::vec![ComponentInfo {
        source_component: Some(prepared.component_index()),
        width: projected.width,
        height: projected.height,
        x_origin: projected.x,
        y_origin: projected.y,
        horizontal_separation: 1,
        vertical_separation: 1,
        sample_format,
    }];
    Ok(Some((prepared, info, component_info)))
}

#[cfg(feature = "std")]
fn is_htj2k_reduced_component_request(options: &PartialDecodeOptions) -> bool {
    options.region.is_none()
        && options.tile.is_none()
        && matches!(
            options.resolution,
            ResolutionLevel::Reduced {
                discard_levels: 1 | 2 | 3 | 5
            }
        )
        && matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

#[cfg(feature = "std")]
fn prepare_htj2k_reduced_component_target<'a>(
    input: &'a [u8],
    options: &PartialDecodeOptions,
) -> Result<
    Option<(
        codestream::PreparedHtj2kReducedComponentDecode<'a>,
        ImageInfo,
        Vec<ComponentInfo>,
    )>,
> {
    if !is_htj2k_reduced_component_request(options) || !input.starts_with(&[0xff, 0x4f]) {
        return Ok(None);
    }
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    let request = codestream::Htj2kReducedComponentDecodeRequest {
        component_index: 0,
        discard_levels,
    };
    let prepared = match discard_levels {
        1 => codestream::ht_lossy::prepare_reduced_component_decode(input, request)
            .map_err(map_codestream_error)?,
        2 => {
            match codestream::ht_lossy::prepare_reduced_component_decode(input, request)
                .map_err(map_codestream_error)?
            {
                Some(prepared) => Some(prepared),
                None => codestream::prepare_htj2k_reduced_component_decode(input, request)
                    .map_err(map_codestream_error)?,
            }
        }
        _ => codestream::prepare_htj2k_reduced_component_decode(input, request)
            .map_err(map_codestream_error)?,
    };
    let Some(prepared) = prepared else {
        return Ok(None);
    };
    let sample_format = SampleFormat::with_byte_order(
        prepared.bits_per_sample(),
        prepared.signed(),
        (prepared.bits_per_sample() > 8).then_some(SampleEndian::Little),
    )?;
    let info = ImageInfo::new(
        prepared.output_width(),
        prepared.output_height(),
        1,
        sample_format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )?;
    let component_info = alloc::vec![ComponentInfo {
        source_component: Some(prepared.component_index()),
        width: prepared.output_width(),
        height: prepared.output_height(),
        x_origin: 0,
        y_origin: 0,
        horizontal_separation: 1,
        vertical_separation: 1,
        sample_format,
    }];
    Ok(Some((prepared, info, component_info)))
}

#[cfg(feature = "std")]
fn decode_owned_htj2k_reduced_component(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let mut workspace = codestream::HtCodestreamDecodeWorkspace::new();
    let Some((prepared, _info, component_info)) =
        prepare_htj2k_reduced_component_target(input, options)?
    else {
        return Ok(None);
    };
    let decoded = codestream::decode_prepared_htj2k_reduced_component_owned_with_workspace(
        &prepared,
        &mut workspace,
    )
    .map_err(map_codestream_error)?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: ComponentLayout::Planar,
        ..DecodeOptions::default()
    };
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

/// Whether a partial request asks for codestream component zero of the
/// whole image at full resolution in planar output.
#[cfg(feature = "std")]
fn is_htj2k_codestream_component_zero_request(options: &PartialDecodeOptions) -> bool {
    options.component_domain == ComponentDomain::Codestream
        && options.region.is_none()
        && options.tile.is_none()
        && matches!(
            options.resolution,
            ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 }
        )
        && matches!(&options.components, ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16])
        && options.max_quality_layers.is_none()
        && options.target_layout == ComponentLayout::Planar
}

/// Codestream component zero of a raw HTJ2K codestream that signals the
/// multiple component transformation, as the two full-decode HTJ2K routes
/// that reconstruct component zero before the inverse transformation return
/// it: the high-component native route and the native component grid with
/// three transformed components. Part 4 Class 0 compares this component
/// (ISO/IEC 15444-4:2024 B.2.3.1.2, page 25).
///
/// Returns the full-decode request that [`decode`] serves through that route,
/// with its image and component descriptions.
#[cfg(feature = "std")]
fn prepare_htj2k_codestream_component_zero_target(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Option<(DecodeOptions, ImageInfo, Vec<ComponentInfo>)>> {
    if !is_htj2k_codestream_component_zero_request(options) || !input.starts_with(&[0xff, 0x4f]) {
        return Ok(None);
    }
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: ComponentLayout::Planar,
        limits: options.limits,
        ..DecodeOptions::default()
    };
    // The order of decode_algorithmic_htj2k_with_workspace: the high-component
    // route first, then the native component grid for supported inputs.
    let component_info = if ht_high_component::prepare(input, &decode_options)?.is_some() {
        part1_component_info(input, &decode_options.requested_components, None)?
    } else {
        let metadata = inspect(input, &InspectOptions::default())?;
        if !matches!(metadata.support, SupportStatus::Supported)
            || metadata.format != InputFormat::Htj2kCodestream
        {
            return Ok(None);
        }
        // Three native-grid components are the transformed ones; the grid
        // route returns component zero before the inverse RCT.
        if !codestream::prepare_htj2k_native_component_grid_decode(input)
            .map_err(map_codestream_error)?
            .is_some_and(|prepared| prepared.requires_component_zero_selection())
        {
            return Ok(None);
        }
        let Some(component_info) =
            validate_htj2k_native_component_grid_request(input, &metadata, &decode_options)?
        else {
            return Ok(None);
        };
        component_info
    };
    let info = decode_shape(input, &decode_options)?.image_info()?;
    Ok(Some((decode_options, info, component_info)))
}

#[cfg(feature = "std")]
fn decode_owned_htj2k_codestream_component_zero(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let Some((decode_options, _info, component_info)) =
        prepare_htj2k_codestream_component_zero_target(input, options)?
    else {
        return Ok(None);
    };
    // Decode through the branch that the target preparation chose, in the
    // order of decode_algorithmic_htj2k_with_workspace, rather than through
    // whichever HTJ2K branch the full decode reaches: only these two return
    // component zero before the inverse RCT.
    let mut workspace = Htj2kDecodeWorkspace::new();
    if let Some(image) = ht_high_component::decode(input, &decode_options, &mut workspace)? {
        return Ok(Some(image));
    }
    let prepared = codestream::prepare_htj2k_native_component_grid_decode(input)
        .map_err(map_codestream_error)?
        .filter(|prepared| prepared.requires_component_zero_selection())
        .ok_or_else(codestream_domain_refusal)?;
    let decoded = codestream::decode_prepared_htj2k_native_component_grid_owned_with_workspace(
        &prepared,
        &mut workspace.codestream,
    )
    .map_err(map_codestream_error)?;
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

#[cfg(feature = "std")]
fn decode_owned_lossy_ht_spatial_region(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let mut workspace = Part1DecodeWorkspace::new();
    decode_owned_lossy_ht_spatial_region_with_workspace(input, options, &mut workspace)
}

#[cfg(feature = "std")]
fn decode_owned_lossy_ht_spatial_region_with_workspace(
    input: &[u8],
    options: &PartialDecodeOptions,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<Option<Image>> {
    let Some((prepared, info, component_info)) =
        prepare_lossy_ht_spatial_region_target(input, options)?
    else {
        return Ok(None);
    };
    let (samples, _) = codestream::ht_lossy::decode_prepared_lossy_ht_spatial_region(
        &prepared,
        &mut workspace.lossy_ht_spatial_region,
    )
    .map_err(map_codestream_error)?;
    Ok(Some(Image {
        info,
        component_info,
        data: ImageData::Planes(alloc::vec![samples]),
    }))
}

fn decode_owned_selective_part1_discard(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let Some(info) = selective_part1_discard_target_info(input, metadata, options)? else {
        return Ok(None);
    };
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let component_indices = partial_component_indices(metadata, &options.components)?;
    let bytes_per_sample = public_bytes_per_sample("sample_format", info.sample_format)?;
    let row_bytes = usize::try_from(info.width)
        .map_err(|_| sample_size_overflow())?
        .checked_mul(bytes_per_sample)
        .ok_or_else(sample_size_overflow)?;
    let plane_len = row_bytes
        .checked_mul(usize::try_from(info.height).map_err(|_| sample_size_overflow())?)
        .ok_or_else(sample_size_overflow)?;
    let mut output = (0..component_indices.len())
        .map(|_| alloc::vec![0_u8; plane_len])
        .collect::<Vec<_>>();
    {
        let mut planes = output
            .iter_mut()
            .map(|samples| {
                PlaneMut::new(
                    samples,
                    info.width,
                    info.height,
                    row_bytes,
                    info.sample_format,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        let mut workspace = Part1DecodeWorkspace::new();
        if !decode_partial_part1_components_into_direct(
            input,
            &mut target,
            options,
            &mut workspace,
        )? {
            return Ok(None);
        }
    }
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial discard decode requires image dimensions",
        )
    })?;
    let source_region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    });
    let discard_levels = match options.resolution {
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
        ResolutionLevel::Full => 0,
    };
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &options.components,
        Some(source_region),
        discard_levels,
    )?;
    #[cfg(all(test, feature = "std"))]
    let component_info = mispredicted_discard_geometry(component_info);
    if component_info
        .iter()
        .any(|component| component.width != info.width || component.height != info.height)
    {
        return Err(J2kError::InternalInvariant {
            message: "planned native component geometry did not match decoded plane dimensions"
                .into(),
        });
    }
    Ok(Some(Image {
        info,
        component_info,
        data: ImageData::Planes(output),
    }))
}

#[cfg(all(test, feature = "std"))]
std::thread_local! {
    /// Whether [`decode_owned_selective_part1_discard`] widens its planned
    /// geometry by one sample, so that tests reach its check of the plan
    /// against the decoded planes.
    static MISPREDICT_DISCARD_GEOMETRY: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(all(test, feature = "std"))]
fn mispredicted_discard_geometry(mut component_info: Vec<ComponentInfo>) -> Vec<ComponentInfo> {
    if MISPREDICT_DISCARD_GEOMETRY.with(core::cell::Cell::get)
        && let Some(component) = component_info.first_mut()
    {
        component.width += 1;
    }
    component_info
}

/// How [`decode_owned_selective_part1_partial`] treats a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectivePartialAdmission {
    /// Another route serves the request, or none does.
    Declined,
    /// The prepared route of the bounded native multi-tile profile serves it.
    NativeMultitile,
    /// The direct selective decode serves it.
    Direct { native_subsampled: bool },
}

/// The header-level gates of [`decode_owned_selective_part1_partial`], shared
/// with [`profile_scoped_target_info`] so that a description follows the
/// route that decodes its request. The refusals here are the route's own.
fn selective_part1_partial_admission(
    metadata: &Metadata,
    codestream_bytes: &[u8],
    options: &PartialDecodeOptions,
) -> Result<SelectivePartialAdmission> {
    if !is_direct_selective_part1_component_profile(codestream_bytes) {
        return Ok(SelectivePartialAdmission::Declined);
    }
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if is_native_multitile_partial_profile(metadata, codestream_bytes, &parsed) {
        return Ok(SelectivePartialAdmission::NativeMultitile);
    }
    if has_multiple_part1_tiles(&parsed) && (options.region.is_some() || options.tile.is_some()) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "spatial multi-tile decode requires the bounded native two-decomposition grayscale profile",
        ));
    }
    if options.tile.is_some() {
        return Ok(SelectivePartialAdmission::Declined);
    }
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|coding_style| {
            coding_style.multiple_component_transform
                && !codestream::is_supported_part1_selective_reversible_mct_region_profile(&parsed)
        })
    {
        return Ok(SelectivePartialAdmission::Declined);
    }
    let native_subsampled =
        codestream::is_supported_part1_native_subsampled_component_profile(&parsed);
    if native_subsampled && options.target_layout != ComponentLayout::Planar {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "subsampled native components require planar output without implicit resampling",
        ));
    }
    if !native_subsampled
        && !matches!(
            options.resolution,
            ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 }
        )
    {
        return Ok(SelectivePartialAdmission::Declined);
    }
    if !native_subsampled
        && options.region.is_none()
        && options.max_quality_layers.is_none()
        && matches!(options.components, ComponentSelection::All)
    {
        return Ok(SelectivePartialAdmission::Declined);
    }
    Ok(SelectivePartialAdmission::Direct { native_subsampled })
}

fn decode_owned_selective_part1_partial(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let native_subsampled =
        match selective_part1_partial_admission(metadata, codestream_bytes, options)? {
            SelectivePartialAdmission::Declined => return Ok(None),
            SelectivePartialAdmission::NativeMultitile => {
                return decode_owned_prepared_part1(input, options).map(Some);
            }
            SelectivePartialAdmission::Direct { native_subsampled } => native_subsampled,
        };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;

    let (region, component_indices) = if native_subsampled {
        (
            direct_part1_region(&parsed, options)?,
            direct_part1_component_indices(&parsed, &options.components)?,
        )
    } else {
        validate_partial_options_without_support(metadata, options)?;
        (
            partial_output_region(metadata, options)?,
            partial_component_indices(metadata, &options.components)?,
        )
    };
    let discard_levels = direct_part1_discard_levels(&parsed, options)?;
    if native_subsampled && discard_levels != 0 {
        let prepared = prepare_part1_decode(input, options)?;
        let mut output = prepared
            .component_info()
            .iter()
            .map(|component| {
                let bytes_per_sample =
                    public_bytes_per_sample("sample_format", component.sample_format)?;
                let len = usize::try_from(component.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(
                        usize::try_from(component.height).map_err(|_| sample_size_overflow())?,
                    )
                    .and_then(|samples| samples.checked_mul(bytes_per_sample))
                    .ok_or_else(sample_size_overflow)?;
                Ok(alloc::vec![0_u8; len])
            })
            .collect::<Result<Vec<_>>>()?;
        {
            let mut planes = output
                .iter_mut()
                .zip(prepared.component_info())
                .map(|(samples, component)| {
                    let bytes_per_sample =
                        public_bytes_per_sample("sample_format", component.sample_format)?;
                    let stride = usize::try_from(component.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(bytes_per_sample)
                        .ok_or_else(sample_size_overflow)?;
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        stride,
                        component.sample_format,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let mut target = ImageViewMut::Planar {
                info: prepared.info(),
                planes: &mut planes,
            };
            execute_prepared_part1_decode_into_with_workspace(
                &prepared,
                &mut target,
                &mut Part1DecodeWorkspace::new(),
                codestream::PreparedPart1ExecutionOptions::default(),
            )?;
        }
        return Ok(Some(Image {
            info: prepared.info().clone(),
            component_info: prepared.component_info().to_vec(),
            data: ImageData::Planes(output),
        }));
    }
    let decoded = codestream::decode_baseline_owned_component_region_selected_with_max_layers(
        codestream_bytes,
        &component_indices,
        codestream::TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
        options.max_quality_layers,
    )
    .map_err(map_codestream_error)?;
    let decode_options = DecodeOptions {
        mode: DecodeMode::Components,
        requested_components: options.components.clone(),
        target_layout: options.target_layout,
        ..DecodeOptions::default()
    };
    let component_info = part1_component_info(
        codestream_bytes,
        &decode_options.requested_components,
        options.region,
    )?;
    decoded_baseline_to_image_with_component_info(decoded, &decode_options, Some(component_info))
        .map(Some)
}

fn decode_owned_prepared_part1(input: &[u8], options: &PartialDecodeOptions) -> Result<Image> {
    let prepared = prepare_part1_decode(input, options)?;
    let mut output = prepared
        .component_info()
        .iter()
        .map(|component| {
            let bytes_per_sample =
                public_bytes_per_sample("sample_format", component.sample_format)?;
            let len = usize::try_from(component.width)
                .map_err(|_| sample_size_overflow())?
                .checked_mul(usize::try_from(component.height).map_err(|_| sample_size_overflow())?)
                .and_then(|samples| samples.checked_mul(bytes_per_sample))
                .ok_or_else(sample_size_overflow)?;
            Ok(alloc::vec![0_u8; len])
        })
        .collect::<Result<Vec<_>>>()?;
    {
        let mut planes = output
            .iter_mut()
            .zip(prepared.component_info())
            .map(|(samples, component)| {
                let bytes_per_sample =
                    public_bytes_per_sample("sample_format", component.sample_format)?;
                let stride = usize::try_from(component.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(bytes_per_sample)
                    .ok_or_else(sample_size_overflow)?;
                PlaneMut::new(
                    samples,
                    component.width,
                    component.height,
                    stride,
                    component.sample_format,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let mut target = ImageViewMut::Planar {
            info: prepared.info(),
            planes: &mut planes,
        };
        execute_prepared_part1_decode_into_with_workspace(
            &prepared,
            &mut target,
            &mut Part1DecodeWorkspace::new(),
            codestream::PreparedPart1ExecutionOptions::default(),
        )?;
    }
    Ok(Image {
        info: prepared.info().clone(),
        component_info: prepared.component_info().to_vec(),
        data: ImageData::Planes(output),
    })
}

/// The work plan of the route that [`decode_partial`] takes for `options`.
///
/// The request's description decides whether, and by which route, it is
/// served, so the plan refuses exactly what the description and the decode
/// refuse. Its selected tiles are those the decode reads. On the general
/// Part 1 path they are exactly the tiles it decodes: every tile for a
/// whole-image request, and otherwise the tiles whose retained
/// tile-components meet the region's projection on a selected component's
/// grid. On the other routes, at a reduced resolution, a tile whose reduced
/// projection on the reference grid misses the reduced region contributes no
/// sample and is dropped.
#[allow(dead_code)]
pub(crate) fn plan_partial_decode_work(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<PartialDecodeWorkPlan> {
    let (_, general) = resolved_partial_decode_target(input, options)?;
    if let Some(general) = general {
        let plan = general.plan;
        // The tiles the general decode reads: every tile for a whole-image
        // request, and otherwise those whose retained tile-components meet
        // the region's projection on a selected component's grid.
        let selected_tiles = codestream::general_part1_request_tiles(
            input,
            &plan.codestream,
            &plan.admission,
            plan.request(),
        )
        .map_err(map_codestream_error)?
        .into_iter()
        .map(|tile| PlannedPartialTile {
            tile_index: tile.tile_index,
            tile_x: tile.tile_x,
            tile_y: tile.tile_y,
            x: tile.x,
            y: tile.y,
            width: tile.width,
            height: tile.height,
        })
        .collect();
        return Ok(PartialDecodeWorkPlan {
            request: options.clone(),
            selected_resolution: PlannedResolution {
                discard_levels: plan.discard_levels,
                codestream_resolution_level: codestream_resolution_level(
                    Some(input),
                    plan.discard_levels,
                ),
                width: plan.info.width,
                height: plan.info.height,
            },
            full_image_full_resolution_fallback: false,
            selected_tiles,
            selected_components: plan.indices,
            work_units: unavailable_partial_work_units(
                "general Part 1 decode does not expose packet or code-block work units",
            ),
            evidence: PartialDecodePlanEvidence::TrueCodestreamPartialCandidate,
        });
    }
    #[cfg(feature = "std")]
    if let Some(info) = htj2k_partial_target_info(input, options)? {
        return plan_htj2k_partial_decode_work(input, options, &info);
    }
    plan_profile_scoped_partial_decode_work(input, options)
}

/// The work plan of the HT partial routes that [`decode_partial_routed`]
/// tries first, for a request one of them serves with output `info`.
#[cfg(feature = "std")]
fn plan_htj2k_partial_decode_work(
    input: &[u8],
    options: &PartialDecodeOptions,
    info: &ImageInfo,
) -> Result<PartialDecodeWorkPlan> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let codestream_bytes = match metadata.format {
        InputFormat::Jph => container::parse(input)
            .map_err(map_container_error)?
            .primary_codestream(input)
            .map_err(map_container_error)?,
        InputFormat::Htj2kCodestream => Some(input),
        _ => primary_part1_codestream_bytes(input, &metadata)?,
    }
    .ok_or_else(|| J2kError::InternalInvariant {
        message: "an HT partial route described an input without a codestream".into(),
    })?;
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let region = general_part1_request_region(&parsed, options).ok_or_else(sample_size_overflow)?;
    let discard_levels = match options.resolution {
        ResolutionLevel::Full => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    Ok(PartialDecodeWorkPlan {
        request: options.clone(),
        selected_resolution: PlannedResolution {
            discard_levels,
            codestream_resolution_level: codestream_resolution_level(
                Some(codestream_bytes),
                discard_levels,
            ),
            width: info.width,
            height: info.height,
        },
        full_image_full_resolution_fallback: false,
        selected_tiles: planned_tiles_for_reduced_region(
            Some(codestream_bytes),
            region,
            discard_levels,
        )?,
        selected_components: partial_component_indices(&metadata, &options.components)?,
        work_units: unavailable_partial_work_units(
            "HTJ2K partial routes do not expose packet or code-block work units",
        ),
        evidence: PartialDecodePlanEvidence::TrueCodestreamPartialCandidate,
    })
}

/// The work plan of the profile-scoped partial routes.
fn plan_profile_scoped_partial_decode_work(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<PartialDecodeWorkPlan> {
    let metadata = inspect(input, &InspectOptions::default())?;
    let codestream_bytes = primary_part1_codestream_bytes(input, &metadata)?;
    if let Some((codestream_bytes, parsed)) = codestream_bytes.and_then(|bytes| {
        codestream::parse(bytes).ok().and_then(|parsed| {
            is_native_multitile_partial_profile(&metadata, bytes, &parsed)
                .then_some((bytes, parsed))
        })
    }) {
        let (region, selected_components) = validate_native_multitile_partial_options(
            &metadata,
            codestream_bytes,
            &parsed,
            options,
        )?;
        return Ok(PartialDecodeWorkPlan {
            request: options.clone(),
            selected_resolution: PlannedResolution {
                discard_levels: 0,
                codestream_resolution_level: codestream_resolution_level(Some(codestream_bytes), 0),
                width: region.width,
                height: region.height,
            },
            full_image_full_resolution_fallback: false,
            selected_tiles: planned_tiles_for_region(Some(codestream_bytes), region)?,
            selected_components,
            work_units: unavailable_partial_work_units(
                "prepared native multi-tile decode retains only intersecting tile, packet and code-block work",
            ),
            evidence: PartialDecodePlanEvidence::TrueCodestreamPartialCandidate,
        });
    }
    // The description that plan_partial_decode_work resolves first refuses
    // the multi-tile spatial requests that no route serves.
    if let Some(plan) = plan_selective_part1_discard(input, &metadata, options)? {
        return Ok(plan);
    }
    let selective_part1_region = options.region.is_some()
        && options.tile.is_none()
        && options.resolution == ResolutionLevel::Full
        && codestream_bytes.is_some_and(|bytes| {
            is_direct_selective_part1_component_profile(bytes)
                && codestream::parse(bytes).is_ok_and(|parsed| {
                    parsed
                        .uniform_effective_coding_style()
                        .is_some_and(|coding_style| !coding_style.multiple_component_transform)
                })
        });
    if selective_part1_region {
        validate_partial_options_without_support(&metadata, options)?;
    } else {
        validate_partial_options(input, &metadata, options)?;
    }
    let region = partial_output_region(&metadata, options)?;
    let requested_components = partial_component_indices(&metadata, &options.components)?;
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial decode planning requires image dimensions from metadata inspection",
        )
    })?;
    if selective_part1_region {
        return Ok(PartialDecodeWorkPlan {
            request: options.clone(),
            selected_resolution: PlannedResolution {
                discard_levels: 0,
                codestream_resolution_level: codestream_resolution_level(codestream_bytes, 0),
                width: region.width,
                height: region.height,
            },
            full_image_full_resolution_fallback: false,
            selected_tiles: planned_tiles_for_region(codestream_bytes, region)?,
            selected_components: requested_components,
            work_units: unavailable_partial_work_units(
                "selective Part 1 region decode does not yet expose packet/code-block jobs through the core work plan",
            ),
            evidence: PartialDecodePlanEvidence::TrueCodestreamPartialCandidate,
        });
    }
    let decoded_components = (0..image.components).collect();

    Ok(PartialDecodeWorkPlan {
        request: options.clone(),
        selected_resolution: PlannedResolution {
            discard_levels: 0,
            codestream_resolution_level: metadata
                .codestream
                .as_ref()
                .and_then(|_| codestream_resolution_level(codestream_bytes, 0)),
            width: image.width,
            height: image.height,
        },
        full_image_full_resolution_fallback: true,
        selected_tiles: planned_tiles_for_region(codestream_bytes, region)?,
        selected_components: decoded_components,
        work_units: unavailable_partial_work_units(
            "full-decode-backed adapter does not expose packet or code-block work units",
        ),
        evidence: PartialDecodePlanEvidence::FullDecodeBackedAdapter,
    })
}

fn plan_selective_part1_discard(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<PartialDecodeWorkPlan>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    let codestream_bytes = primary_part1_codestream_bytes(input, metadata)?;
    let native_subsampled = matches!(discard_levels, 1 | 2)
        && codestream_bytes
            .and_then(|bytes| codestream::parse(bytes).ok())
            .is_some_and(|parsed| {
                codestream::is_supported_part1_native_subsampled_component_profile(&parsed)
            });
    let info = if native_subsampled {
        partial_decode_target_info(input, options)?
    } else {
        let Some(info) = selective_part1_discard_target_info(input, metadata, options)? else {
            return Ok(None);
        };
        info
    };
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial discard planning requires image dimensions",
        )
    })?;
    let selected_components = partial_component_indices(metadata, &options.components)?;
    let selected_region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    });
    Ok(Some(PartialDecodeWorkPlan {
        request: options.clone(),
        selected_resolution: PlannedResolution {
            discard_levels,
            codestream_resolution_level: codestream_resolution_level(
                codestream_bytes,
                discard_levels,
            ),
            width: info.width,
            height: info.height,
        },
        full_image_full_resolution_fallback: false,
        selected_tiles: planned_tiles_for_reduced_region(
            codestream_bytes,
            selected_region,
            discard_levels,
        )?,
        selected_components,
        work_units: unavailable_partial_work_units(
            "selective Part 1 discard parses all packet headers but excludes higher-resolution code-block jobs before Tier-1",
        ),
        evidence: PartialDecodePlanEvidence::TrueCodestreamPartialCandidate,
    }))
}

fn reduced_part1_region(
    siz: &codestream::SizMarker,
    region: Region,
    discard_levels: u8,
) -> Result<Region> {
    let reduced = siz
        .absolute_reference_region(codestream::TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        })
        .and_then(|region| region.to_component_grid(1, 1))
        .and_then(|region| region.reduce(discard_levels))
        .map_err(map_codestream_error)?;
    Ok(Region {
        x: reduced.x0(),
        y: reduced.y0(),
        width: reduced.width(),
        height: reduced.height(),
    })
}

fn codestream_resolution_level(codestream_bytes: Option<&[u8]>, discard_levels: u8) -> Option<u8> {
    let codestream = codestream::parse(codestream_bytes?).ok()?;
    let decomposition_levels = codestream
        .uniform_effective_coding_style()?
        .decomposition_levels;
    decomposition_levels.checked_sub(discard_levels)
}

fn planned_tiles_for_region(
    codestream_bytes: Option<&[u8]>,
    region: Region,
) -> Result<Vec<PlannedPartialTile>> {
    let Some(codestream_bytes) = codestream_bytes else {
        return Ok(Vec::new());
    };
    let codestream = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    let tile_plan = codestream::plan_tile_region_decode(
        &codestream,
        codestream::TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
    )
    .map_err(map_codestream_error)?;
    Ok(tile_plan
        .tiles
        .into_iter()
        .map(|planned| PlannedPartialTile {
            tile_index: planned.tile.tile_index,
            tile_x: planned.tile.tile_x,
            tile_y: planned.tile.tile_y,
            x: planned.tile.x,
            y: planned.tile.y,
            width: planned.tile.width,
            height: planned.tile.height,
        })
        .collect())
}

/// The tiles of [`planned_tiles_for_region`] that contribute a sample to
/// `region` at `discard_levels`: a tile whose reduced projection on the
/// reference grid, ceil(x / 2^d) as in equation B-14, misses the region's has
/// no sample there in any component, since a component grid is coarser.
fn planned_tiles_for_reduced_region(
    codestream_bytes: Option<&[u8]>,
    region: Region,
    discard_levels: u8,
) -> Result<Vec<PlannedPartialTile>> {
    let tiles = planned_tiles_for_region(codestream_bytes, region)?;
    let Some(codestream_bytes) = codestream_bytes.filter(|_| discard_levels != 0) else {
        return Ok(tiles);
    };
    let siz = codestream::parse(codestream_bytes)
        .map_err(map_codestream_error)?
        .siz;
    let projection = |origin: u32, start: u32, length: u32| -> (u64, u64) {
        let scale = 1_u64 << discard_levels.min(32);
        let start = u64::from(origin) + u64::from(start);
        let end = start + u64::from(length);
        (start.div_ceil(scale), end.div_ceil(scale))
    };
    let overlaps = |a: (u64, u64), b: (u64, u64)| a.0.max(b.0) < a.1.min(b.1);
    let region_x = projection(siz.image_origin_x, region.x, region.width);
    let region_y = projection(siz.image_origin_y, region.y, region.height);
    Ok(tiles
        .into_iter()
        .filter(|tile| {
            overlaps(projection(siz.image_origin_x, tile.x, tile.width), region_x)
                && overlaps(
                    projection(siz.image_origin_y, tile.y, tile.height),
                    region_y,
                )
        })
        .collect())
}

fn unavailable_partial_work_units(status: &'static str) -> PlannedPartialWorkUnits {
    PlannedPartialWorkUnits {
        packet_detail: WorkUnitDetail::NotAvailableYet { status },
        code_block_detail: WorkUnitDetail::NotAvailableYet { status },
    }
}

/// The request shape of [`decode_owned_multitile_partial_region`]: a raw
/// codestream whose partial support is otherwise refused, at full resolution,
/// with every component and the one bounded two-by-two region.
fn is_multitile_partial_region_request(
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Option<Region> {
    if metadata.format != InputFormat::J2kCodestream
        || !matches!(
            metadata.support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::PartialDecodeMode,
                ..
            }
        )
        || options.resolution != ResolutionLevel::Full
        || options.tile.is_some()
        || options.components != ComponentSelection::All
    {
        return None;
    }
    options
        .region
        .filter(|region| region.x == 2 && region.y == 0 && region.width == 2 && region.height == 2)
}

/// The output description of [`decode_owned_multitile_partial_region`] for a
/// request of its shape. The route itself admits the codestream when it
/// decodes, so a description here precedes a decode that may still refuse.
/// Its refusals are the route's own, as [`decode_partial`] returns them.
fn multitile_partial_region_target_info(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<ImageInfo>> {
    let Some(region) = is_multitile_partial_region_request(metadata, options) else {
        return Ok(None);
    };
    codestream::admit_multitile_grayscale_region(
        input,
        codestream::TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
    )
    .map_err(map_codestream_error)?;
    ImageInfo::new(
        region.width,
        region.height,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        options.target_layout,
    )
    .map(Some)
}

fn decode_owned_multitile_partial_region(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    let Some(region) = is_multitile_partial_region_request(metadata, options) else {
        return Ok(None);
    };
    let decoded = codestream::decode_multitile_grayscale_region_owned(
        input,
        codestream::TileRegionRequest {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        },
    )
    .map_err(map_codestream_error)?;
    let info = ImageInfo::new(
        decoded.width,
        decoded.height,
        1,
        SampleFormat::U8,
        ColorModel::Grayscale,
        options.target_layout,
    )?;
    let plane = decoded
        .components
        .first()
        .ok_or_else(|| J2kError::InternalInvariant {
            message: "owned partial decode returned no component planes".into(),
        })?
        .samples
        .clone();

    match options.target_layout {
        ComponentLayout::Planar => Ok(Some(Image {
            component_info: uniform_component_info(&info, true),
            info,
            data: ImageData::Planes(alloc::vec![plane]),
        })),
        ComponentLayout::Interleaved => Ok(Some(Image {
            component_info: uniform_component_info(&info, true),
            info,
            data: ImageData::Interleaved(plane),
        })),
    }
}

pub fn decode_partial_into(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &PartialDecodeOptions,
) -> Result<()> {
    let mut workspace = Part1DecodeWorkspace::new();
    decode_partial_into_with_workspace(input, target, options, &mut workspace)
}

/// Prepare the direct selective Part 1 route once for repeated execution.
///
/// This API deliberately rejects compatibility/fallback decode profiles: a
/// returned value always represents the packet-indexed, caller-planar route.
pub fn prepare_part1_decode<'a>(
    input: &'a [u8],
    options: &PartialDecodeOptions,
) -> Result<PreparedPart1Decode<'a>> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    if options.target_layout != ComponentLayout::Planar {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "prepared Part 1 decode requires planar component output",
        ));
    }
    let metadata = inspect(input, &InspectOptions::default())?;
    validate_partial_quality_layer_profile(input, &metadata, options)?;
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;
    if codestream_domain_reaches_component_transform(input, &metadata, options)? {
        return Err(codestream_domain_refusal());
    }
    let codestream_bytes = primary_part1_codestream_bytes(input, &metadata)?.ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "prepared Part 1 decode requires a Part 1 codestream",
        )
    })?;
    if !is_direct_selective_part1_component_profile(codestream_bytes) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "input is outside the direct selective Part 1 component profile",
        ));
    }
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|coding_style| {
            coding_style.multiple_component_transform
                && !codestream::is_supported_part1_selective_reversible_mct_region_profile(&parsed)
        })
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "prepared selective component decode does not split MCT inputs",
        ));
    }
    let native_multitile_partial =
        is_native_multitile_partial_profile(&metadata, codestream_bytes, &parsed);
    if has_multiple_part1_tiles(&parsed)
        && (options.region.is_some() || options.tile.is_some())
        && !native_multitile_partial
    {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "prepared spatial multi-tile decode requires the bounded native two-decomposition grayscale profile",
        ));
    }
    if options.tile.is_some() && !native_multitile_partial {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "prepared Part 1 tile decode requires the bounded native multi-tile profile",
        ));
    }
    let info = partial_decode_target_info(input, options)?;
    let discard_levels = match options.resolution {
        ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 } => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    let native_subsampled =
        codestream::is_supported_part1_native_subsampled_component_profile(&parsed);
    if native_subsampled {
        direct_part1_discard_levels(&parsed, options)?;
    } else if discard_levels == 0 {
        validate_partial_options_without_support(&metadata, options)?;
    } else if selective_part1_discard_target_info(input, &metadata, options)?.is_none() {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "input is outside the direct selective Part 1 discard profile",
        ));
    }
    let (region, component_indices) = if native_multitile_partial {
        validate_native_multitile_partial_options(&metadata, codestream_bytes, &parsed, options)?
    } else if native_subsampled {
        (
            direct_part1_region(&parsed, options)?,
            direct_part1_component_indices(&parsed, &options.components)?,
        )
    } else {
        (
            partial_output_region(&metadata, options)?,
            partial_component_indices(&metadata, &options.components)?,
        )
    };
    let component_info = part1_component_info_at_resolution(
        codestream_bytes,
        &ComponentSelection::Indices(component_indices.clone()),
        Some(region),
        discard_levels,
    )?;
    let codestream = codestream::prepare_part1_component_decode(
        codestream_bytes,
        codestream::Part1ComponentDecodeRequest {
            component_indices: &component_indices,
            region: codestream::TileRegionRequest {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            },
            discard_levels,
            max_layers: options.max_quality_layers,
        },
    )
    .map_err(map_codestream_error)?;
    Ok(PreparedPart1Decode {
        info,
        component_info,
        codestream,
    })
}

/// Inspect raw Part 1 image and component properties from an immutable
/// positioned-read source without constructing a decode request.
pub fn inspect_part1_source(
    source: &dyn codestream::source::CodestreamSource,
) -> Result<Part1SourceInspection> {
    let inspected = codestream::inspect_part1_source(source).map_err(map_codestream_error)?;
    part1_source_inspection(inspected)
}

fn part1_source_inspection(
    inspected: codestream::Part1SourceInspection,
) -> Result<Part1SourceInspection> {
    let first = inspected
        .components
        .first()
        .ok_or_else(sample_size_overflow)?;
    let sample_format = SampleFormat::with_byte_order(
        first.bits_per_sample,
        first.signed,
        (first.bits_per_sample > 8).then_some(SampleEndian::Little),
    )?;
    let component_count = u16::try_from(inspected.components.len()).map_err(|_| {
        unsupported(
            UnsupportedFeature::ComponentLayout,
            "source component count exceeds the public image model",
        )
    })?;
    let image = ImageInfo::new(
        inspected.image_width,
        inspected.image_height,
        component_count,
        sample_format,
        match component_count {
            1 => ColorModel::Grayscale,
            3 => ColorModel::Rgb,
            _ => ColorModel::Unknown,
        },
        ComponentLayout::Planar,
    )?;
    let components = inspected
        .components
        .into_iter()
        .map(|component| {
            Ok(ComponentInfo {
                source_component: Some(component.component_index),
                width: component.width,
                height: component.height,
                x_origin: component.x_origin,
                y_origin: component.y_origin,
                horizontal_separation: component.horizontal_separation,
                vertical_separation: component.vertical_separation,
                sample_format: SampleFormat::with_byte_order(
                    component.bits_per_sample,
                    component.signed,
                    (component.bits_per_sample > 8).then_some(SampleEndian::Little),
                )?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Part1SourceInspection { image, components })
}

#[cfg(test)]
mod part1_source_inspection_tests {
    use super::*;

    #[test]
    fn source_inspection_matches_slice_metadata_and_prepared_descriptors() {
        let planes = [
            (0_u8..48).collect::<Vec<_>>(),
            (0_u8..24).map(|value| value.wrapping_mul(3)).collect(),
            (0_u8..12).map(|value| value.wrapping_mul(7)).collect(),
        ];
        let fixture = codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            8,
            6,
            &[
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: &planes[0],
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 1,
                    samples: &planes[1],
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: &planes[2],
                },
            ],
        )
        .unwrap();
        let source = codestream::source::SliceSource::new(&fixture);
        let inspected = inspect_part1_source(&source).unwrap();
        let slice_metadata = inspect(&fixture, &InspectOptions::default()).unwrap();
        assert_eq!(Some(&inspected.image), slice_metadata.image.as_ref());
        let component_indices = [0, 1, 2];
        let prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &component_indices,
                region: codestream::TileRegionRequest {
                    x: 0,
                    y: 0,
                    width: 8,
                    height: 6,
                },
                discard_levels: 0,
                max_layers: None,
            },
        )
        .unwrap();
        assert_eq!(inspected.components, prepared.component_info());
    }

    #[test]
    fn source_inspection_preserves_heterogeneous_component_samples() {
        let planes = [vec![0_u8; 16], vec![0_u8; 8], vec![0_u8; 4]];
        let mut fixture = codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            4,
            4,
            &[
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 1,
                    vertical_separation: 1,
                    samples: &planes[0],
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 1,
                    samples: &planes[1],
                },
                codestream::SubsampledU8TestComponent {
                    horizontal_separation: 2,
                    vertical_separation: 2,
                    samples: &planes[2],
                },
            ],
        )
        .unwrap();
        // This project-authored fixture begins with SOC followed by SIZ. Its
        // three-byte component records start at byte 42; mutate only Ssizi so
        // inspection must retain per-component precision and signedness even
        // though the encoded packet samples remain irrelevant to inspection.
        assert_eq!(&fixture[..4], &[0xff, 0x4f, 0xff, 0x51]);
        fixture[45] = 0x8b; // signed 12-bit component one
        fixture[48] = 0x0f; // unsigned 16-bit component two

        let inspected =
            inspect_part1_source(&codestream::source::SliceSource::new(&fixture)).unwrap();
        assert_eq!(inspected.components.len(), 3);
        assert_eq!(
            inspected
                .components
                .iter()
                .map(|component| (
                    component.sample_format.bits_per_sample,
                    component.sample_format.signed,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![(8, false, 1, 1), (12, true, 2, 1), (16, false, 2, 2)]
        );
    }

    struct FailingSource;

    impl codestream::source::CodestreamSource for FailingSource {
        fn len(&self) -> core::result::Result<u64, codestream::source::SourceError> {
            Ok(64)
        }

        fn read_exact_at(
            &self,
            offset: u64,
            destination: &mut [u8],
        ) -> core::result::Result<(), codestream::source::SourceError> {
            Err(codestream::source::SourceError::new(
                codestream::source::SourceErrorKind::Io,
                offset,
                destination.len() as u64,
                64_u64.saturating_sub(offset),
                "injected positioned failure",
            ))
        }
    }

    #[test]
    fn source_inspection_preserves_io_category_and_range_provenance() {
        assert!(matches!(
            inspect_part1_source(&FailingSource),
            Err(J2kError::Source {
                offset: 0,
                requested: 2,
                available: 64,
                ref message,
            }) if message.contains("injected positioned failure")
        ));
    }

    #[test]
    fn source_inspection_classifies_malformed_later_marker_as_invalid_input() {
        let samples = (0_u8..16).collect::<Vec<_>>();
        let mut fixture =
            codestream::encode_planar_u8_no_decomp_test_fixture(4, 4, &[&samples]).unwrap();
        let eoc_prefix = fixture.len() - 2;
        assert_eq!(&fixture[eoc_prefix..], &[0xff, 0xd9]);
        fixture[eoc_prefix] = 0xfe;

        assert!(matches!(
            inspect_part1_source(&codestream::source::SliceSource::new(&fixture)),
            Err(J2kError::InvalidInput {
                offset: Some(offset),
                ref message,
            }) if offset == eoc_prefix as u64 && message.contains("marker prefix")
        ));
    }
}

/// Prepare a raw Part 1 codestream from an immutable positioned-read source.
///
/// This is the application boundary for large files and container image
/// segments: bind a [`codestream::source::FileSource`] directly, or wrap it in
/// [`codestream::source::SubrangeSource`] so logical byte zero is the start of
/// a NITF/JP2 codestream subrange. The returned plan borrows and is permanently
/// bound to that source. Container parsing is intentionally outside this raw
/// codestream entry point.
pub fn prepare_part1_decode_from_source<'a>(
    source: &'a dyn codestream::source::CodestreamSource,
    request: codestream::Part1ComponentDecodeRequest<'_>,
) -> Result<PreparedPart1Decode<'a>> {
    let codestream = codestream::prepare_part1_component_decode_from_source(source, request)
        .map_err(map_codestream_error)?;
    prepared_part1_source_decode(codestream, request)
}

/// Explicit retained-resource ceilings for a Part 1 source index.
pub use codestream::Part1SourceIndexLimits;
pub use codestream::source::{
    CodestreamSource, SliceSource, SourceError, SourceErrorKind, SourceMetrics,
};
pub use codestream::{Part1ComponentDecodeRequest, TileRegionRequest};

/// Reusable validated raw Part 1 headers bound to one immutable positioned source.
/// See [`codestream::Part1SourceIndex`] for construction budgets and source lifetime.
pub struct Part1SourceIndex<S>(codestream::Part1SourceIndex<S>);

impl<S: codestream::source::CodestreamSource> Part1SourceIndex<S> {
    /// Validate and index using explicit retained header and metadata ceilings.
    pub fn new_with_limits(source: S, limits: Part1SourceIndexLimits) -> Result<Self> {
        codestream::Part1SourceIndex::new_with_limits(source, limits)
            .map(Self)
            .map_err(map_codestream_error)
    }

    /// Read and validate the bounded header index once, retaining no image pixels.
    pub fn new(source: S) -> Result<Self> {
        codestream::Part1SourceIndex::new(source)
            .map(Self)
            .map_err(map_codestream_error)
    }

    /// Inspect retained image and component metadata without source reads.
    pub fn inspect(&self) -> Result<Part1SourceInspection> {
        part1_source_inspection(self.0.inspect().map_err(map_codestream_error)?)
    }

    /// Prepare a window without rereading unrelated tile headers.
    pub fn prepare(
        &self,
        request: codestream::Part1ComponentDecodeRequest<'_>,
    ) -> Result<PreparedPart1Decode<'_>> {
        let prepared = self.0.prepare(request).map_err(map_codestream_error)?;
        prepared_part1_source_decode(prepared, request)
    }

    /// Access the immutable source and its physical read metrics.
    pub fn source(&self) -> &S {
        self.0.source()
    }

    /// Retained marker bytes, excluding metadata and allocator overhead.
    pub fn header_bytes(&self) -> usize {
        self.0.header_bytes()
    }

    /// Validated tile-part count.
    pub fn tile_part_count(&self) -> usize {
        self.0.tile_part_count()
    }
}

fn prepared_part1_source_decode<'a>(
    codestream: codestream::PreparedPart1ComponentDecode<'a>,
    request: codestream::Part1ComponentDecodeRequest<'_>,
) -> Result<PreparedPart1Decode<'a>> {
    if request.max_layers.is_some() && codestream.codestream_declared_quality_layers() != Some(1) {
        let (image_width, image_height) = codestream.codestream_image_dimensions();
        if request.max_layers == Some(0) {
            return Err(J2kError::InvalidParameter {
                parameter: "max_quality_layers",
                message: "maximum quality layers must be at least one",
            });
        }
        if !codestream.codestream_supports_native_quality_layers()
            || request.component_indices != [0]
            || request.region.x != 0
            || request.region.y != 0
            || request.region.width != image_width
            || request.region.height != image_height
            || request.discard_levels != 0
        {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "source-backed quality-layer selection requires the bounded full-image single-component two-layer LRCP profile",
            ));
        }
    }
    if codestream.codestream_has_subsampled_components() {
        if request.discard_levels > 2 {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "source-backed subsampled selective decode supports at most two discarded resolution levels",
            ));
        }
        if request.discard_levels == 2
            && !codestream.codestream_supports_native_subsampled_discard(2)
        {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "two-level source-backed subsampled selective decode requires the bounded reversible native subsampled profile with at least two decompositions",
            ));
        }
    }
    let (width, height) = codestream.output_dimensions();
    let components = u16::try_from(codestream.component_indices().len()).map_err(|_| {
        unsupported(
            UnsupportedFeature::ComponentLayout,
            "source-backed component selection exceeds the public image model",
        )
    })?;
    let first_output = codestream
        .component_outputs()
        .first()
        .ok_or_else(sample_size_overflow)?;
    let sample_format = SampleFormat::with_byte_order(
        first_output.bits_per_sample,
        first_output.signed,
        (first_output.bits_per_sample > 8).then_some(SampleEndian::Little),
    )?;
    let info = ImageInfo::new(
        width,
        height,
        components,
        sample_format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )?;
    let component_info = codestream
        .component_outputs()
        .iter()
        .map(|output| {
            Ok(ComponentInfo {
                source_component: Some(output.component_index),
                width: output.width,
                height: output.height,
                x_origin: output.x_origin,
                y_origin: output.y_origin,
                horizontal_separation: output.horizontal_separation,
                vertical_separation: output.vertical_separation,
                sample_format: SampleFormat::with_byte_order(
                    output.bits_per_sample,
                    output.signed,
                    (output.bits_per_sample > 8).then_some(SampleEndian::Little),
                )?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(PreparedPart1Decode {
        info,
        component_info,
        codestream,
    })
}

/// Options for [`execute_prepared_part1_decode`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part1ExecutionOptions {
    /// Count the reconstruction work reported in [`Part1DecodeWork`]. When
    /// `false`, every reported counter is zero.
    pub collect_work_counters: bool,
}

impl Part1ExecutionOptions {
    /// Returns these options with `collect_work_counters` replaced.
    #[must_use]
    pub fn with_collect_work_counters(mut self, collect_work_counters: bool) -> Self {
        self.collect_work_counters = collect_work_counters;
        self
    }
}

/// Reconstruction work performed by one prepared Part 1 execution.
///
/// Counters are populated only when
/// [`Part1ExecutionOptions::collect_work_counters`] is set. They describe work
/// for the observed execution, not a resource bound or a performance promise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part1DecodeWork {
    /// Code-blocks entropy decoded.
    pub code_blocks_decoded: u64,
    /// Coefficients produced by code-block decoding.
    pub tier1_coefficients: u64,
    /// Samples processed by inverse wavelet synthesis.
    pub dwt_samples: u64,
    /// Coefficients loaded into synthesis.
    pub synthesis_coefficients_loaded: u64,
    /// Values filtered horizontally during synthesis.
    pub synthesis_horizontal_values: u64,
    /// Values filtered vertically during synthesis.
    pub synthesis_vertical_values: u64,
    /// Lifting updates applied during synthesis.
    pub synthesis_lifting_updates: u64,
    /// Samples written by synthesis.
    pub synthesis_output_samples: u64,
    /// Component tiles reconstructed through windowed synthesis.
    pub windowed_synthesis_component_tiles: u64,
    /// Component tiles reconstructed through full synthesis.
    pub full_synthesis_component_tiles: u64,
}

impl Part1DecodeWork {
    fn from_stage_timings(timings: &codestream::DecodeStageTimings) -> Self {
        Self {
            code_blocks_decoded: timings.code_blocks_decoded,
            tier1_coefficients: timings.tier1_coefficients,
            dwt_samples: timings.dwt_samples,
            synthesis_coefficients_loaded: timings.synthesis_coefficients_loaded,
            synthesis_horizontal_values: timings.synthesis_horizontal_values,
            synthesis_vertical_values: timings.synthesis_vertical_values,
            synthesis_lifting_updates: timings.synthesis_lifting_updates,
            synthesis_output_samples: timings.synthesis_output_samples,
            windowed_synthesis_component_tiles: timings.windowed_synthesis_component_tiles,
            full_synthesis_component_tiles: timings.full_synthesis_component_tiles,
        }
    }
}

/// Execute a prepared Part 1 plan into caller-owned planar rows.
///
/// Uses the default execution policy and optionally reports work counters.
/// Output is unspecified after an execution-time entropy decode failure. The
/// target is fully validated before execution, but independent work may already
/// have committed rows when a later block fails. Decode into staging storage
/// when an application requires transactional publication.
///
/// # Errors
/// Invalid or mismatched targets, unsupported layouts, source failures and
/// reconstruction failures return structured [`J2kError`].
pub fn execute_prepared_part1_decode(
    prepared: &PreparedPart1Decode<'_>,
    target: &mut ImageViewMut<'_>,
    workspace: &mut Part1DecodeWorkspace,
    options: &Part1ExecutionOptions,
) -> Result<Part1DecodeWork> {
    let execution = codestream::PreparedPart1ExecutionOptions {
        instrumentation: if options.collect_work_counters {
            codestream::DecodeInstrumentation::WorkCounters
        } else {
            codestream::DecodeInstrumentation::None
        },
        ..Default::default()
    };
    let timings =
        execute_prepared_part1_decode_into_with_workspace(prepared, target, workspace, execution)?;
    Ok(if options.collect_work_counters {
        Part1DecodeWork::from_stage_timings(&timings)
    } else {
        Part1DecodeWork::default()
    })
}

/// Execute a prepared Part 1 plan into caller-owned planar rows.
///
/// Output is unspecified after an execution-time entropy decode failure. The
/// target is fully validated before execution, but independent work may already
/// have committed rows when a later block fails. Decode into staging storage
/// when an application requires transactional publication.
pub fn execute_prepared_part1_decode_into_with_workspace(
    prepared: &PreparedPart1Decode<'_>,
    target: &mut ImageViewMut<'_>,
    workspace: &mut Part1DecodeWorkspace,
    options: codestream::PreparedPart1ExecutionOptions,
) -> Result<codestream::DecodeStageTimings> {
    let full_synthesis_options = codestream::FullSynthesisExecutionOptions::from(options);
    execute_prepared_part1_decode_into_with_workspace_and_full_synthesis_options(
        prepared,
        target,
        workspace,
        options,
        full_synthesis_options,
    )
}

/// Execute a prepared Part 1 plan with explicit large full-synthesis policy.
pub fn execute_prepared_part1_decode_into_with_workspace_and_full_synthesis_options(
    prepared: &PreparedPart1Decode<'_>,
    target: &mut ImageViewMut<'_>,
    workspace: &mut Part1DecodeWorkspace,
    options: codestream::PreparedPart1ExecutionOptions,
    full_synthesis_options: codestream::FullSynthesisExecutionOptions,
) -> Result<codestream::DecodeStageTimings> {
    validate_image_view_mut(target)?;
    validate_decode_target_components(&prepared.info, &prepared.component_info, target)?;
    let ImageViewMut::Planar { planes, .. } = target else {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "prepared Part 1 decode requires planar caller output",
        ));
    };
    let mut output_planes = planes
        .iter_mut()
        .map(|plane| codestream::ComponentPlaneMut {
            samples: &mut *plane.samples,
            stride_bytes: plane.stride_bytes,
        })
        .collect::<Vec<_>>();
    codestream::execute_prepared_part1_component_decode_into_with_workspace_and_full_synthesis_options(
        &prepared.codestream,
        &mut output_planes,
        &mut workspace.codestream,
        options,
        full_synthesis_options,
    )
    .map_err(map_codestream_error)
}

/// Partial decode into caller-owned buffers with reusable selective Part 1
/// reconstruction scratch.
pub fn decode_partial_into_with_workspace(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &PartialDecodeOptions,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<()> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }
    validate_image_view_mut(target)?;
    enforce_partial_decode_limits(input, options, DecodeMode::Components)?;

    let mut owned_options = options.clone();
    owned_options.target_layout = match target {
        ImageViewMut::Planar { .. } => ComponentLayout::Planar,
        ImageViewMut::Interleaved { .. } => ComponentLayout::Interleaved,
    };
    let (expected_info, general) = resolved_partial_decode_target(input, &owned_options)?;
    if let Some(general) = general {
        return decode_general_part1_partial_into(input, *general, target, &owned_options);
    }
    #[cfg(feature = "std")]
    let htj2k_codestream_component_zero = matches!(target, ImageViewMut::Planar { .. })
        && prepare_htj2k_codestream_component_zero_target(input, &owned_options)?.is_some();
    #[cfg(not(feature = "std"))]
    let htj2k_codestream_component_zero = false;
    let direct_component_info = if htj2k_codestream_component_zero {
        Some(decode_partial_component_info(input, &owned_options)?)
    } else if matches!(target, ImageViewMut::Planar { .. }) {
        let metadata = inspect(input, &InspectOptions::default())?;
        primary_part1_codestream_bytes(input, &metadata)?
            .filter(|bytes| is_direct_selective_part1_component_profile(bytes))
            .map(|_| decode_partial_component_info(input, &owned_options))
            .transpose()?
    } else {
        None
    };
    if let Some(component_info) = direct_component_info.as_deref() {
        validate_decode_target_components(&expected_info, component_info, target)?;
    } else {
        validate_decode_target(&expected_info, target)?;
    }
    // Native planes of the HTJ2K codestream-domain route keep their own
    // grids.
    #[cfg(feature = "std")]
    if htj2k_codestream_component_zero
        && let Some(decoded) = decode_owned_htj2k_codestream_component_zero(input, &owned_options)?
    {
        return copy_native_component_image_into_target(&decoded, target);
    }
    #[cfg(feature = "std")]
    if let Some(decoded) =
        decode_owned_lossy_ht_spatial_region_with_workspace(input, &owned_options, workspace)?
    {
        return copy_native_component_image_into_target(&decoded, target);
    }
    if decode_partial_part1_components_into_direct(input, target, &owned_options, workspace)? {
        return Ok(());
    }
    let decoded = decode_partial(input, &owned_options)?;
    copy_image_into_target(&decoded, target)
}

/// Serve a caller-owned partial request whose target description comes from
/// a general Part 1 plan. A planar target's planes follow the plan's
/// component descriptors, which may differ in grid and sample format; an
/// interleaved target, which the plan admits only for one shared grid and
/// format, follows the image description.
///
/// The description can come from the plan for a request that a
/// profile-scoped decode route still serves, such as a multi-tile spatial
/// window. Such a request keeps the route and output of [`decode_partial`],
/// copied as before; only a request that every profile-scoped route refuses
/// decodes from the plan.
fn decode_general_part1_partial_into(
    input: &[u8],
    general: GeneralPartialTarget,
    target: &mut ImageViewMut<'_>,
    options: &PartialDecodeOptions,
) -> Result<()> {
    let GeneralPartialTarget { plan, metadata } = general;
    let planar = matches!(target, ImageViewMut::Planar { .. });
    if planar {
        validate_decode_target_components(&plan.info, &plan.component_info, target)?;
    } else {
        validate_decode_target(&plan.info, target)?;
    }
    if let Some(image) = decode_partial_established_route(input, &metadata, options)? {
        return copy_image_into_target(&image, target);
    }
    let decoded = decode_general_part1_plan(input, plan, options)?;
    if planar {
        copy_native_component_image_into_target(&decoded, target)
    } else {
        copy_image_into_target(&decoded, target)
    }
}

/// The image of [`decode_partial`] when a route other than the general Part 1
/// path serves `options`, or `None` when every such route refuses it as the
/// general path's to serve.
fn decode_partial_established_route(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<Image>> {
    #[cfg(feature = "std")]
    if let Some(image) = decode_partial_ht_routes(input, options)? {
        return Ok(Some(image));
    }
    match decode_partial_profile_scoped(input, metadata, options) {
        Ok((image, _)) => Ok(Some(image)),
        Err(refusal) if general_part1_partial_fallback(&refusal) => Ok(None),
        Err(error) => Err(error),
    }
}

fn decode_partial_part1_components_into_direct(
    input: &[u8],
    target: &mut ImageViewMut<'_>,
    options: &PartialDecodeOptions,
    workspace: &mut Part1DecodeWorkspace,
) -> Result<bool> {
    let discard_levels = match options.resolution {
        ResolutionLevel::Full | ResolutionLevel::Reduced { discard_levels: 0 } => 0,
        ResolutionLevel::Reduced { discard_levels } => discard_levels,
    };
    if !matches!(target, ImageViewMut::Planar { .. }) {
        return Ok(false);
    }
    let metadata = inspect(input, &InspectOptions::default())?;
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, &metadata)? else {
        return Ok(false);
    };
    if !is_direct_selective_part1_component_profile(codestream_bytes) {
        return Ok(false);
    }
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if is_native_multitile_partial_profile(&metadata, codestream_bytes, &parsed) {
        let prepared = prepare_part1_decode(input, options)?;
        execute_prepared_part1_decode_into_with_workspace(
            &prepared,
            target,
            workspace,
            codestream::PreparedPart1ExecutionOptions::default(),
        )?;
        return Ok(true);
    }
    if options.tile.is_some() {
        return Ok(false);
    }
    let ImageViewMut::Planar { planes, .. } = target else {
        return Ok(false);
    };
    if parsed
        .uniform_effective_coding_style()
        .is_some_and(|coding_style| coding_style.multiple_component_transform)
    {
        return Ok(false);
    }
    let native_subsampled =
        codestream::is_supported_part1_native_subsampled_component_profile(&parsed);
    if native_subsampled {
        direct_part1_discard_levels(&parsed, options)?;
    } else if discard_levels == 0 {
        validate_partial_options_without_support(&metadata, options)?;
    } else if selective_part1_discard_target_info(input, &metadata, options)?.is_none() {
        return Ok(false);
    }
    let region = if native_subsampled {
        direct_part1_region(&parsed, options)?
    } else {
        partial_output_region(&metadata, options)?
    };
    let component_indices = if native_subsampled {
        direct_part1_component_indices(&parsed, &options.components)?
    } else {
        partial_component_indices(&metadata, &options.components)?
    };
    let mut output_planes = planes
        .iter_mut()
        .map(|plane| codestream::ComponentPlaneMut {
            samples: &mut *plane.samples,
            stride_bytes: plane.stride_bytes,
        })
        .collect::<Vec<_>>();
    codestream::decode_part1_component_request_into_with_workspace(
        codestream_bytes,
        codestream::Part1ComponentDecodeRequest {
            component_indices: &component_indices,
            region: codestream::TileRegionRequest {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            },
            discard_levels,
            max_layers: options.max_quality_layers,
        },
        &mut output_planes,
        &mut workspace.codestream,
    )
    .map_err(map_codestream_error)?;
    Ok(true)
}

#[cfg(feature = "std")]
mod scalable_lossless;
#[cfg(feature = "std")]
pub use scalable_lossless::{
    LosslessEncodeLimits, LosslessEncodeRequirements, encode_lossless_bypass_with_limits,
    encode_with_limits, lossless_bypass_encode_requirements, lossless_encode_requirements,
};

/// Convenience encode that owns the returned codestream or container bytes.
///
/// Borrows [`ImageView`] only during the call. Defaults encode lossless JP2 with
/// zero levels; other requests require their documented Part 1 profile.
///
/// # Errors
/// Invalid input storage/options, unsupported combinations, checked resource
/// limits and unattainable target rates return structured [`J2kError`].
pub fn encode(image: ImageView<'_>, options: &EncodeOptions) -> Result<Vec<u8>> {
    #[cfg(feature = "std")]
    if scalable_lossless::is_scalable_lossless(image, options) {
        return encode_with_limits(image, options, &LosslessEncodeLimits::default());
    }
    validate_image_view(&image)?;

    let mut output = Vec::new();
    encode_into(image, &mut output, options)?;
    Ok(output)
}

/// Encode a raw lossless HTJ2K codestream through the repo-owned HT block
/// coder.
pub fn encode_htj2k(image: ImageView<'_>, options: &Htj2kEncodeOptions) -> Result<Vec<u8>> {
    validate_image_view(&image)?;
    if options.decomposition_levels > 1 {
        return Err(unsupported(
            UnsupportedFeature::WaveletTransform,
            "HTJ2K encode supports zero or one reversible 5/3 decomposition level",
        ));
    }
    #[cfg(feature = "std")]
    {
        let info = image_info(image);
        validate_htj2k_encode_image_info(info)?;
        if is_native_grayscale_u8_encode(info) {
            return match options.decomposition_levels {
                0 => encode_native_htj2k_grayscale_u8_no_decomp(image),
                1 => encode_native_htj2k_grayscale_u8_one_decomp(image),
                _ => unreachable!(),
            };
        }
        if is_native_rgb_u8_encode(info) {
            return match options.decomposition_levels {
                0 => encode_native_htj2k_rgb_u8_no_decomp(image),
                1 => encode_native_htj2k_rgb_u8_one_decomp(image),
                _ => unreachable!(),
            };
        }
        if is_native_grayscale_u16_le_ht_encode(info) {
            return match options.decomposition_levels {
                0 => encode_native_htj2k_grayscale_u16_le_no_decomp(image),
                1 => encode_native_htj2k_grayscale_u16_le_one_decomp(image),
                _ => unreachable!(),
            };
        }
        if is_native_rgb_u16_le_ht_encode(info) {
            return match options.decomposition_levels {
                0 => encode_native_htj2k_rgb_u16_le_no_decomp(image),
                1 => encode_native_htj2k_rgb_u16_le_one_decomp(image),
                _ => unreachable!(),
            };
        }
        Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "HTJ2K encode supports native grayscale/RGB u8 and u16_le input",
        ))
    }

    #[cfg(not(feature = "std"))]
    {
        let _ = image;
        Err(unsupported(
            UnsupportedFeature::EntropyCoder,
            "HTJ2K encode requires the std feature",
        ))
    }
}

/// Encode a lossless HTJ2K codestream in a deterministic JPH container.
///
/// This additive container route accepts the same bounded greyscale/RGB,
/// planar/interleaved, unsigned `U8`/`U16_LE`, zero-or-one reversible 5/3
/// decomposition matrix as [`encode_htj2k`]. It preserves the raw encoder's
/// one-tile, one-layer, LRCP, no-MCT profile and places its exact output bytes
/// in the container's single contiguous codestream box.
pub fn encode_htj2k_jph(image: ImageView<'_>, options: &Htj2kEncodeOptions) -> Result<Vec<u8>> {
    #[cfg(feature = "std")]
    {
        let info = image_info(image);
        let codestream = encode_htj2k(image, options)?;
        let mut output = Vec::new();
        write_jph_encode_output(info, &codestream, &mut output)?;
        Ok(output)
    }

    #[cfg(not(feature = "std"))]
    {
        encode_htj2k(image, options)
    }
}

/// Encode a bounded lossy raw HTJ2K codestream.
///
/// Accepts explicit greyscale or RGB, unsigned `U8` or `U16_LE`, in planar or
/// interleaved views with matching plane metadata and checked byte strides.
/// Padding is ignored; storage through the last active row byte is required.
/// The fixed profile uses exactly two irreversible 9/7 levels, no MCT, one
/// tile/part/layer, LRCP, default precincts, 64×64 blocks and zero origins.
/// Each axis is 4–8192 samples, with at most 1,048,576 reference pixels and
/// 3,145,728 component samples. Format, geometry, rate and extents are checked
/// before image-sized conversion; conversion and analysis reserve fallibly.
/// Generated raw streams are bounded to 32 MiB. This does not guarantee recovery
/// from every allocator failure in bounded per-block entropy scratch.
///
/// Decode successful output with [`DecodeMode::Components`], all components,
/// full resolution, and either output layout. Rendered, partial and selected
/// component requests are not part of this profile. Rate/distortion monotonicity
/// is measured on the finite qualification matrix, not guaranteed for all images.
pub fn encode_htj2k_lossy(
    image: ImageView<'_>,
    options: &Htj2kLossyEncodeOptions,
) -> Result<Vec<u8>> {
    #[cfg(feature = "std")]
    {
        let info = image_info(image);
        if !matches!(
            (info.components, info.color_model),
            (1, ColorModel::Grayscale) | (3, ColorModel::Rgb)
        ) || !matches!(info.sample_format, SampleFormat::U8 | SampleFormat::U16_LE)
        {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "lossy HT requires explicit greyscale/RGB with unsigned U8 or U16_LE samples",
            ));
        }
        let count = usize::from(info.components);
        let bits = info.sample_format.bits_per_sample;
        codestream::ht_lossy::encode_byte_budget(
            info.width,
            info.height,
            bits,
            count,
            options.bits_per_pixel,
        )
        .map_err(map_codestream_error)?;
        let bytes = usize::from(bits / 8);
        let row = checked_row_bytes(info.width, 1, bytes)?;
        let mut refs: [&[u8]; 3] = [&[]; 3];
        let mut strides = [0; 3];
        let mut converted: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        match image {
            ImageView::Planar { planes, .. } => {
                if info.layout != ComponentLayout::Planar || planes.len() != count {
                    return Err(J2kError::InvalidParameter {
                        parameter: "planes",
                        message: "lossy HT plane count and layout must match image info",
                    });
                }
                for (c, plane) in planes.iter().enumerate() {
                    if plane.width != info.width
                        || plane.height != info.height
                        || plane.sample_format != info.sample_format
                    {
                        return Err(J2kError::InvalidParameter {
                            parameter: "planes",
                            message: "lossy HT plane metadata must match image info",
                        });
                    }
                    validate_ht_lossy_extent(plane.samples, plane.stride_bytes, row, info.height)?;
                    refs[c] = plane.samples;
                    strides[c] = plane.stride_bytes;
                }
            }
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => {
                if info.layout != ComponentLayout::Interleaved {
                    return Err(J2kError::InvalidParameter {
                        parameter: "info.layout",
                        message: "interleaved view requires interleaved image info",
                    });
                }
                let packed_row = checked_row_bytes(info.width, info.components, bytes)?;
                validate_ht_lossy_extent(samples, stride_bytes, packed_row, info.height)?;
                if count == 1 {
                    refs[0] = samples;
                    strides[0] = stride_bytes;
                } else {
                    let plane_len = row
                        .checked_mul(info.height as usize)
                        .ok_or_else(sample_size_overflow)?;
                    for plane in &mut converted[..count] {
                        plane
                            .try_reserve_exact(plane_len)
                            .map_err(|_| sample_size_overflow())?;
                    }
                    for y in 0..info.height as usize {
                        for pixel in samples[y * stride_bytes..y * stride_bytes + packed_row]
                            .chunks_exact(count * bytes)
                        {
                            for (c, plane) in converted[..count].iter_mut().enumerate() {
                                plane.extend_from_slice(&pixel[c * bytes..(c + 1) * bytes]);
                            }
                        }
                    }
                    for (c, plane) in converted[..count].iter().enumerate() {
                        refs[c] = plane;
                        strides[c] = row;
                    }
                }
            }
        }
        codestream::ht_lossy::encode_planar(
            info.width,
            info.height,
            bits,
            &refs[..count],
            &strides[..count],
            options.bits_per_pixel,
        )
        .map_err(map_codestream_error)
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = (image, options);
        Err(unsupported(
            UnsupportedFeature::EntropyCoder,
            "lossy HT encode requires the std feature",
        ))
    }
}

#[cfg(feature = "std")]
fn validate_ht_lossy_extent(samples: &[u8], stride: usize, row: usize, height: u32) -> Result<()> {
    if stride < row {
        return Err(J2kError::InvalidParameter {
            parameter: "stride_bytes",
            message: "lossy HT stride must contain one active row",
        });
    }
    let required = stride
        .checked_mul(height as usize - 1)
        .and_then(|n| n.checked_add(row))
        .ok_or_else(sample_size_overflow)?;
    if samples.len() < required {
        return Err(J2kError::BufferTooSmall {
            required,
            provided: samples.len(),
        });
    }
    Ok(())
}

/// Encode the exact [`encode_htj2k_lossy`] output in a deterministic JPH container.
/// The rate budget excludes the 85-byte container header; native decoding uses
/// the same full-component profile as raw output, without JPH rendering.
pub fn encode_htj2k_lossy_jph(
    image: ImageView<'_>,
    options: &Htj2kLossyEncodeOptions,
) -> Result<Vec<u8>> {
    #[cfg(feature = "std")]
    {
        let raw = encode_htj2k_lossy(image, options)?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(raw.len().checked_add(85).ok_or_else(sample_size_overflow)?)
            .map_err(|_| sample_size_overflow())?;
        write_jph_encode_output(image_info(image), &raw, &mut output)?;
        Ok(output)
    }
    #[cfg(not(feature = "std"))]
    {
        encode_htj2k_lossy(image, options)
    }
}

/// Append encoded bytes to a caller-owned growable vector.
///
/// This is not a fixed-capacity slice API. A failure does not promise that an
/// existing vector is unchanged; use [`encode`] when owned result publication
/// is convenient. Input storage and profile admission are the same as [`encode`].
pub fn encode_into(
    image: ImageView<'_>,
    output: &mut Vec<u8>,
    options: &EncodeOptions,
) -> Result<()> {
    #[cfg(feature = "std")]
    if scalable_lossless::is_scalable_lossless(image, options) {
        let bytes = encode_with_limits(image, options, &LosslessEncodeLimits::default())?;
        output
            .try_reserve(bytes.len())
            .map_err(|_| sample_size_overflow())?;
        output.extend_from_slice(&bytes);
        return Ok(());
    }
    validate_image_view(&image)?;
    encode_part1_lossless_into(image, output, options)
}

#[cfg(feature = "std")]
fn encode_part1_lossless_into(
    image: ImageView<'_>,
    output: &mut Vec<u8>,
    options: &EncodeOptions,
) -> Result<()> {
    validate_encode_options(options)?;
    let info = image_info(image);
    validate_encode_image_info(info)?;
    if (9..=15).contains(&info.sample_format.bits_per_sample) {
        if info.components != 1 || !matches!(options.quality, EncodeQuality::Lossless) {
            return Err(unsupported(
                UnsupportedFeature::ComponentLayout,
                "9–15-bit Part 1 encode requires lossless greyscale",
            ));
        }
        let (samples, stride_bytes) = match image {
            ImageView::Planar { planes, .. } => (planes[0].samples, planes[0].stride_bytes),
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => (samples, stride_bytes),
        };
        let bytes = codestream::encode_grayscale_u16_le_with_precision(
            codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            info.sample_format.bits_per_sample,
            options.decomposition_levels,
            options.tile_size.map(|tile| codestream::TileSize {
                width: tile.width,
                height: tile.height,
            }),
        )
        .map_err(map_codestream_error)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&bytes),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &bytes, options, output)?,
        }
        return Ok(());
    }
    if let EncodeQuality::TargetRate { bits_per_pixel } = options.quality {
        let budget = target_rate_codestream_byte_budget(info, bits_per_pixel)?;
        let codestream = encode_native_target_rate(image, budget, options.decomposition_levels)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
        }
        return Ok(());
    }
    if options.tile_size.is_some()
        && !((is_native_grayscale_u8_encode(info)
            || is_native_rgb_u8_encode(info)
            || is_native_grayscale_u16_le_encode(info)
            || is_native_rgb_u16_le_encode(info))
            && options.decomposition_levels == 2)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "tile-size encode is currently limited to grayscale/RGB u8 or u16_le with exactly two decomposition levels",
        ));
    }
    if matches!(options.decomposition_levels, 1 | 2) {
        if is_native_grayscale_u8_encode(info) {
            let codestream = if let Some(tile_size) = options.tile_size {
                encode_native_grayscale_u8_decomp_multitile(image, tile_size)?
            } else {
                encode_native_grayscale_u8_decomp(image, options.decomposition_levels)?
            };
            match options.format {
                OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
                OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
            }
            return Ok(());
        }
        if is_native_rgb_u8_encode(info) {
            let codestream = if let Some(tile_size) = options.tile_size {
                encode_native_rgb_u8_decomp_multitile(image, tile_size)?
            } else {
                encode_native_rgb_u8_decomp(image, options.decomposition_levels)?
            };
            match options.format {
                OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
                OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
            }
            return Ok(());
        }
        if is_native_grayscale_u16_le_encode(info) {
            let codestream = if let Some(tile_size) = options.tile_size {
                encode_native_grayscale_u16_le_decomp_multitile(image, tile_size)?
            } else {
                encode_native_grayscale_u16_le_decomp(image, options.decomposition_levels)?
            };
            match options.format {
                OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
                OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
            }
            return Ok(());
        }
        if is_native_rgb_u16_le_encode(info) {
            let codestream = if let Some(tile_size) = options.tile_size {
                encode_native_rgb_u16_le_decomp_multitile(image, tile_size)?
            } else {
                encode_native_rgb_u16_le_decomp(image, options.decomposition_levels)?
            };
            match options.format {
                OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
                OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
            }
            return Ok(());
        }
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "decomposition encode currently supports native grayscale/RGB u8 and u16_le input for levels 1 or 2",
        ));
    }
    if is_native_grayscale_u8_encode(info) {
        let codestream = encode_native_grayscale_u8_no_decomp(image)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
        }
        return Ok(());
    }
    if is_native_rgb_u8_encode(info) {
        let codestream = encode_native_rgb_u8_no_decomp(image)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
        }
        return Ok(());
    }
    if is_native_grayscale_u16_le_encode(info) {
        let codestream = encode_native_grayscale_u16_le_no_decomp(image)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
        }
        return Ok(());
    }
    if is_native_rgb_u16_le_encode(info) {
        let codestream = encode_native_rgb_u16_le_no_decomp(image)?;
        match options.format {
            OutputFormat::J2kCodestream => output.extend_from_slice(&codestream),
            OutputFormat::Jp2 => write_jp2_encode_output(info, &codestream, options, output)?,
        }
        return Ok(());
    }

    Err(unsupported(
        UnsupportedFeature::ComponentLayout,
        "baseline encode supports only native grayscale/RGB u8 and u16_le no-decomposition profiles plus grayscale/RGB u8 and u16_le one- and two-decomposition profiles",
    ))
}

#[cfg(feature = "std")]
fn is_native_grayscale_u8_encode(info: &ImageInfo) -> bool {
    info.components == 1
        && matches!(
            info.color_model,
            ColorModel::Grayscale | ColorModel::Unknown
        )
        && info.sample_format == SampleFormat::U8
}

#[cfg(feature = "std")]
fn is_native_rgb_u8_encode(info: &ImageInfo) -> bool {
    info.components == 3
        && matches!(info.color_model, ColorModel::Rgb | ColorModel::Unknown)
        && info.sample_format == SampleFormat::U8
}

#[cfg(feature = "std")]
fn is_native_grayscale_u16_le_encode(info: &ImageInfo) -> bool {
    info.components == 1
        && matches!(
            info.color_model,
            ColorModel::Grayscale | ColorModel::Unknown
        )
        && info.sample_format == SampleFormat::U16_LE
}

#[cfg(feature = "std")]
fn is_native_rgb_u16_le_encode(info: &ImageInfo) -> bool {
    info.components == 3
        && matches!(info.color_model, ColorModel::Rgb | ColorModel::Unknown)
        && info.sample_format == SampleFormat::U16_LE
}

#[cfg(feature = "std")]
fn target_rate_codestream_byte_budget(info: &ImageInfo, bits_per_pixel: f32) -> Result<usize> {
    if !bits_per_pixel.is_finite() || bits_per_pixel <= 0.0 {
        return Err(J2kError::InvalidParameter {
            parameter: "quality.bits_per_pixel",
            message: "target rate must be finite and greater than zero",
        });
    }
    let pixels = u64::from(info.width)
        .checked_mul(u64::from(info.height))
        .ok_or_else(sample_size_overflow)?;
    let complete_bits = f64::from(bits_per_pixel) * pixels as f64;
    if !complete_bits.is_finite() || complete_bits < 8.0 || complete_bits > u64::MAX as f64 {
        return Err(J2kError::InvalidParameter {
            parameter: "quality.bits_per_pixel",
            message: "target rate does not produce a representable non-zero whole-byte codestream budget",
        });
    }
    usize::try_from((complete_bits.floor() as u64) / 8).map_err(|_| sample_size_overflow())
}

#[cfg(feature = "std")]
fn encode_native_target_rate(
    image: ImageView<'_>,
    codestream_byte_budget: usize,
    decomposition_levels: u8,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    if !matches!(
        (info.components, info.color_model),
        (1, ColorModel::Grayscale) | (3, ColorModel::Rgb)
    ) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "target-rate encode requires an explicit grayscale or RGB colour model",
        ));
    }
    let target = codestream::Part1LossyRateTarget {
        codestream_byte_budget,
        decomposition_levels,
    };
    if is_native_grayscale_u8_encode(info) {
        let input = match image {
            ImageView::Planar { planes, .. } => {
                let plane = planes.first().ok_or(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "grayscale encode requires one input plane",
                })?;
                codestream::GrayscaleU8Encode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                }
            }
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
        };
        return codestream::encode_grayscale_u8_target_rate(input, target)
            .map_err(map_codestream_error);
    }
    if is_native_grayscale_u16_le_encode(info) {
        let input = match image {
            ImageView::Planar { planes, .. } => {
                let plane = planes.first().ok_or(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "grayscale encode requires one input plane",
                })?;
                codestream::GrayscaleU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                }
            }
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
        };
        return codestream::encode_grayscale_u16_le_target_rate(input, target)
            .map_err(map_codestream_error);
    }
    if is_native_rgb_u8_encode(info) {
        let owned;
        let (samples, stride_bytes) = match image {
            ImageView::Planar { planes, .. } => {
                owned = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
                (
                    &owned[..],
                    usize::try_from(info.width).map_err(|_| sample_size_overflow())? * 3,
                )
            }
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => (samples, stride_bytes),
        };
        return codestream::encode_rgb_u8_target_rate(
            codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            target,
        )
        .map_err(map_codestream_error);
    }
    if is_native_rgb_u16_le_encode(info) {
        let owned;
        let (samples, stride_bytes) = match image {
            ImageView::Planar { planes, .. } => {
                owned = interleaved_rgb_from_planes(info, planes, SampleFormat::U16_LE)?;
                (
                    &owned[..],
                    usize::try_from(info.width).map_err(|_| sample_size_overflow())? * 6,
                )
            }
            ImageView::Interleaved {
                samples,
                stride_bytes,
                ..
            } => (samples, stride_bytes),
        };
        return codestream::encode_rgb_u16_le_target_rate(
            codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            target,
        )
        .map_err(map_codestream_error);
    }
    Err(unsupported(
        UnsupportedFeature::ComponentLayout,
        "target-rate encode supports native grayscale/RGB u8 and u16_le input",
    ))
}

#[cfg(feature = "std")]
fn is_native_grayscale_u16_le_ht_encode(info: &ImageInfo) -> bool {
    info.components == 1
        && matches!(
            info.color_model,
            ColorModel::Grayscale | ColorModel::Unknown
        )
        && is_unsigned_u16_le_precision(info.sample_format)
}

#[cfg(feature = "std")]
fn is_native_rgb_u16_le_ht_encode(info: &ImageInfo) -> bool {
    info.components == 3
        && matches!(info.color_model, ColorModel::Rgb | ColorModel::Unknown)
        && is_unsigned_u16_le_precision(info.sample_format)
}

#[cfg(feature = "std")]
fn is_unsigned_u16_le_precision(format: SampleFormat) -> bool {
    (9..=16).contains(&format.bits_per_sample)
        && !format.signed
        && format.byte_order == Some(SampleEndian::Little)
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u8_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::encode_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_grayscale_u8_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    let input = match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            }
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::GrayscaleU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        },
    };
    codestream::encode_htj2k_grayscale_u8_no_decomp(input).map_err(map_codestream_error)
}

#[cfg(feature = "std")]
fn encode_native_htj2k_grayscale_u8_one_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    let input = match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            }
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::GrayscaleU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        },
    };
    codestream::encode_htj2k_grayscale_u8_one_decomp(input).map_err(map_codestream_error)
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u8_decomp(
    image: ImageView<'_>,
    decomposition_levels: u8,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            encode_grayscale_u8_decomp_codestream(
                codestream::GrayscaleU8Encode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                },
                decomposition_levels,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => encode_grayscale_u8_decomp_codestream(
            codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            decomposition_levels,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_grayscale_u8_decomp_codestream(
    input: codestream::GrayscaleU8Encode<'_>,
    decomposition_levels: u8,
) -> codestream::Result<Vec<u8>> {
    match decomposition_levels {
        1 => codestream::encode_grayscale_u8_one_decomp(input),
        2 => codestream::encode_grayscale_u8_two_decomp(input),
        _ => Err(codestream::CodestreamError::Unsupported {
            offset: None,
            marker: None,
            construct: codestream::UnsupportedConstruct::WaveletTransform,
            message: "native grayscale u8 decomposition encode supports exactly one or two levels",
        }),
    }
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u8_decomp_multitile(
    image: ImageView<'_>,
    tile_size: TileSize,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    let codestream_tile_size = codestream::TileSize {
        width: tile_size.width,
        height: tile_size.height,
    };
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::encode_grayscale_u8_two_decomp_multitile(
                codestream::GrayscaleU8Encode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                },
                codestream_tile_size,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_grayscale_u8_two_decomp_multitile(
            codestream::GrayscaleU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            codestream_tile_size,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u8_decomp(image: ImageView<'_>, decomposition_levels: u8) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
            encode_rgb_u8_decomp_codestream(
                codestream::RgbU8Encode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(3)
                        .ok_or_else(sample_size_overflow)?,
                },
                decomposition_levels,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => encode_rgb_u8_decomp_codestream(
            codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            decomposition_levels,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u8_decomp_multitile(
    image: ImageView<'_>,
    tile_size: TileSize,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    let codestream_tile_size = codestream::TileSize {
        width: tile_size.width,
        height: tile_size.height,
    };
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
            codestream::encode_rgb_u8_two_decomp_multitile(
                codestream::RgbU8Encode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(3)
                        .ok_or_else(sample_size_overflow)?,
                },
                codestream_tile_size,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_rgb_u8_two_decomp_multitile(
            codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            codestream_tile_size,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_rgb_u8_decomp_codestream(
    input: codestream::RgbU8Encode<'_>,
    decomposition_levels: u8,
) -> codestream::Result<Vec<u8>> {
    match decomposition_levels {
        1 => codestream::encode_rgb_u8_one_decomp(input),
        2 => codestream::encode_rgb_u8_two_decomp(input),
        _ => Err(codestream::CodestreamError::Unsupported {
            offset: None,
            marker: None,
            construct: codestream::UnsupportedConstruct::WaveletTransform,
            message: "native RGB u8 decomposition encode supports exactly one or two levels",
        }),
    }
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u16_le_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::encode_grayscale_u16_le_no_decomp(codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_grayscale_u16_le_no_decomp(codestream::GrayscaleU16LeEncode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_grayscale_u16_le_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    let input = match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            }
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::GrayscaleU16LeEncode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        },
    };
    codestream::encode_htj2k_grayscale_u16_le_no_decomp_with_precision(
        input,
        info.sample_format.bits_per_sample,
    )
    .map_err(map_codestream_error)
}

#[cfg(feature = "std")]
fn encode_native_htj2k_grayscale_u16_le_one_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    let input = match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples: plane.samples,
                stride_bytes: plane.stride_bytes,
            }
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::GrayscaleU16LeEncode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        },
    };
    codestream::encode_htj2k_grayscale_u16_le_one_decomp_with_precision(
        input,
        info.sample_format.bits_per_sample,
    )
    .map_err(map_codestream_error)
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u16_le_decomp(
    image: ImageView<'_>,
    decomposition_levels: u8,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            encode_grayscale_u16_le_decomp_codestream(
                codestream::GrayscaleU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                },
                decomposition_levels,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => encode_grayscale_u16_le_decomp_codestream(
            codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            decomposition_levels,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_grayscale_u16_le_decomp_multitile(
    image: ImageView<'_>,
    tile_size: TileSize,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    let codestream_tile_size = codestream::TileSize {
        width: tile_size.width,
        height: tile_size.height,
    };
    match image {
        ImageView::Planar { planes, .. } => {
            let plane = planes.first().ok_or(J2kError::InvalidParameter {
                parameter: "planes",
                message: "grayscale encode requires one input plane",
            })?;
            codestream::encode_grayscale_u16_le_two_decomp_multitile(
                codestream::GrayscaleU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: plane.samples,
                    stride_bytes: plane.stride_bytes,
                },
                codestream_tile_size,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_grayscale_u16_le_two_decomp_multitile(
            codestream::GrayscaleU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            codestream_tile_size,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_grayscale_u16_le_decomp_codestream(
    input: codestream::GrayscaleU16LeEncode<'_>,
    decomposition_levels: u8,
) -> codestream::Result<Vec<u8>> {
    match decomposition_levels {
        1 => codestream::encode_grayscale_u16_le_one_decomp(input),
        2 => codestream::encode_grayscale_u16_le_two_decomp(input),
        _ => Err(codestream::CodestreamError::Unsupported {
            offset: None,
            marker: None,
            construct: codestream::UnsupportedConstruct::WaveletTransform,
            message: "native grayscale u16 decomposition encode supports exactly one or two levels",
        }),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u8_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
            codestream::encode_rgb_u8_no_decomp(codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples: &samples,
                stride_bytes: usize::try_from(info.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(3)
                    .ok_or_else(sample_size_overflow)?,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_rgb_u8_no_decomp(codestream::RgbU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_rgb_u8_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
            codestream::encode_htj2k_rgb_u8_no_decomp(codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples: &samples,
                stride_bytes: usize::try_from(info.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(3)
                    .ok_or_else(sample_size_overflow)?,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_htj2k_rgb_u8_no_decomp(codestream::RgbU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_rgb_u8_one_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U8)?;
            codestream::encode_htj2k_rgb_u8_one_decomp(codestream::RgbU8Encode {
                width: info.width,
                height: info.height,
                samples: &samples,
                stride_bytes: usize::try_from(info.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(3)
                    .ok_or_else(sample_size_overflow)?,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_htj2k_rgb_u8_one_decomp(codestream::RgbU8Encode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u16_le_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U16_LE)?;
            codestream::encode_rgb_u16_le_no_decomp(codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples: &samples,
                stride_bytes: usize::try_from(info.width)
                    .map_err(|_| sample_size_overflow())?
                    .checked_mul(6)
                    .ok_or_else(sample_size_overflow)?,
            })
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_rgb_u16_le_no_decomp(codestream::RgbU16LeEncode {
            width: info.width,
            height: info.height,
            samples,
            stride_bytes,
        })
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_rgb_u16_le_no_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, info.sample_format)?;
            codestream::encode_htj2k_rgb_u16_le_no_decomp_with_precision(
                codestream::RgbU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(6)
                        .ok_or_else(sample_size_overflow)?,
                },
                info.sample_format.bits_per_sample,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_htj2k_rgb_u16_le_no_decomp_with_precision(
            codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            info.sample_format.bits_per_sample,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_htj2k_rgb_u16_le_one_decomp(image: ImageView<'_>) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, info.sample_format)?;
            codestream::encode_htj2k_rgb_u16_le_one_decomp_with_precision(
                codestream::RgbU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(6)
                        .ok_or_else(sample_size_overflow)?,
                },
                info.sample_format.bits_per_sample,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_htj2k_rgb_u16_le_one_decomp_with_precision(
            codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            info.sample_format.bits_per_sample,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u16_le_decomp(
    image: ImageView<'_>,
    decomposition_levels: u8,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U16_LE)?;
            encode_rgb_u16_le_decomp_codestream(
                codestream::RgbU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(6)
                        .ok_or_else(sample_size_overflow)?,
                },
                decomposition_levels,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => encode_rgb_u16_le_decomp_codestream(
            codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            decomposition_levels,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_native_rgb_u16_le_decomp_multitile(
    image: ImageView<'_>,
    tile_size: TileSize,
) -> Result<Vec<u8>> {
    let info = image_info(image);
    let codestream_tile_size = codestream::TileSize {
        width: tile_size.width,
        height: tile_size.height,
    };
    match image {
        ImageView::Planar { planes, .. } => {
            let samples = interleaved_rgb_from_planes(info, planes, SampleFormat::U16_LE)?;
            codestream::encode_rgb_u16_le_two_decomp_multitile(
                codestream::RgbU16LeEncode {
                    width: info.width,
                    height: info.height,
                    samples: &samples,
                    stride_bytes: usize::try_from(info.width)
                        .map_err(|_| sample_size_overflow())?
                        .checked_mul(6)
                        .ok_or_else(sample_size_overflow)?,
                },
                codestream_tile_size,
            )
            .map_err(map_codestream_error)
        }
        ImageView::Interleaved {
            samples,
            stride_bytes,
            ..
        } => codestream::encode_rgb_u16_le_two_decomp_multitile(
            codestream::RgbU16LeEncode {
                width: info.width,
                height: info.height,
                samples,
                stride_bytes,
            },
            codestream_tile_size,
        )
        .map_err(map_codestream_error),
    }
}

#[cfg(feature = "std")]
fn encode_rgb_u16_le_decomp_codestream(
    input: codestream::RgbU16LeEncode<'_>,
    decomposition_levels: u8,
) -> codestream::Result<Vec<u8>> {
    match decomposition_levels {
        1 => codestream::encode_rgb_u16_le_one_decomp(input),
        2 => codestream::encode_rgb_u16_le_two_decomp(input),
        _ => Err(codestream::CodestreamError::Unsupported {
            offset: None,
            marker: None,
            construct: codestream::UnsupportedConstruct::WaveletTransform,
            message: "native RGB u16 decomposition encode supports exactly one or two levels",
        }),
    }
}

#[cfg(feature = "std")]
fn interleaved_rgb_from_planes(
    info: &ImageInfo,
    planes: &[Plane<'_>],
    sample_format: SampleFormat,
) -> Result<Vec<u8>> {
    if planes.len() != 3 {
        return Err(J2kError::InvalidParameter {
            parameter: "planes",
            message: "RGB encode requires exactly three input planes",
        });
    }
    let bytes_per_sample = bytes_per_sample(sample_format)?;
    let row_bytes = checked_row_bytes(info.width, 1, bytes_per_sample)?;
    for plane in planes {
        if plane.width != info.width || plane.height != info.height {
            return Err(J2kError::InvalidParameter {
                parameter: "planes",
                message: "encode plane dimensions must match image info",
            });
        }
        if plane.sample_format != sample_format {
            return Err(J2kError::InvalidParameter {
                parameter: "planes",
                message: "RGB native encode planes must match the image sample format",
            });
        }
        if plane.stride_bytes < row_bytes {
            return Err(J2kError::InvalidParameter {
                parameter: "plane.stride_bytes",
                message: "encode plane stride must be at least one packed row",
            });
        }
    }

    let capacity = pixel_count(info.width, info.height)?
        .checked_mul(3)
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or_else(sample_size_overflow)?;
    let mut interleaved = Vec::with_capacity(capacity);
    let width = info.width as usize;
    for y in 0..info.height as usize {
        let red_row = plane_row(planes[0], y, row_bytes)?;
        let green_row = plane_row(planes[1], y, row_bytes)?;
        let blue_row = plane_row(planes[2], y, row_bytes)?;
        match bytes_per_sample {
            1 => {
                for x in 0..width {
                    interleaved.push(red_row[x]);
                    interleaved.push(green_row[x]);
                    interleaved.push(blue_row[x]);
                }
            }
            2 => {
                for x in 0..width {
                    let sample_offset = x * 2;
                    interleaved.extend_from_slice(&red_row[sample_offset..sample_offset + 2]);
                    interleaved.extend_from_slice(&green_row[sample_offset..sample_offset + 2]);
                    interleaved.extend_from_slice(&blue_row[sample_offset..sample_offset + 2]);
                }
            }
            _ => {
                for x in 0..width {
                    let sample_offset = x
                        .checked_mul(bytes_per_sample)
                        .ok_or_else(sample_size_overflow)?;
                    interleaved.extend_from_slice(
                        &red_row[sample_offset..sample_offset + bytes_per_sample],
                    );
                    interleaved.extend_from_slice(
                        &green_row[sample_offset..sample_offset + bytes_per_sample],
                    );
                    interleaved.extend_from_slice(
                        &blue_row[sample_offset..sample_offset + bytes_per_sample],
                    );
                }
            }
        }
    }
    Ok(interleaved)
}

#[cfg(feature = "std")]
fn plane_row(plane: Plane<'_>, y: usize, row_bytes: usize) -> Result<&[u8]> {
    let row_start = y
        .checked_mul(plane.stride_bytes)
        .ok_or_else(sample_size_overflow)?;
    checked_byte_slice(plane.samples, row_start, row_bytes)
}

#[cfg(not(feature = "std"))]
fn encode_part1_lossless_into(
    image: ImageView<'_>,
    output: &mut Vec<u8>,
    options: &EncodeOptions,
) -> Result<()> {
    let _ = (image, output, options);
    Err(unsupported(
        UnsupportedFeature::OutputFormat,
        "baseline encode requires the std feature in this implementation slice",
    ))
}

#[cfg(feature = "std")]
fn validate_encode_options(options: &EncodeOptions) -> Result<()> {
    if options.progression_order != ProgressionOrder::Lrcp {
        return Err(unsupported(
            UnsupportedFeature::ProgressionOrder,
            "baseline encode currently emits deterministic LRCP progression only",
        ));
    }
    match options.quality {
        EncodeQuality::Lossless => {
            if options.transform != WaveletTransform::Reversible53 {
                return Err(unsupported(
                    UnsupportedFeature::WaveletTransform,
                    "lossless encode requires the reversible 5/3 transform",
                ));
            }
            if options.decomposition_levels > 2 {
                return Err(unsupported(
                    UnsupportedFeature::WaveletTransform,
                    "lossless encode supports decomposition level 0 and grayscale/RGB u8 or u16_le decomposition levels 1 or 2 only",
                ));
            }
        }
        EncodeQuality::TargetRate { .. } => {
            if options.transform != WaveletTransform::Irreversible97 {
                return Err(unsupported(
                    UnsupportedFeature::WaveletTransform,
                    "target-rate encode requires the irreversible 9/7 transform",
                ));
            }
            if options.decomposition_levels != 2 {
                return Err(unsupported(
                    UnsupportedFeature::WaveletTransform,
                    "the qualified target-rate profile requires exactly two decomposition levels",
                ));
            }
            if options.tile_size.is_some() {
                return Err(unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "target-rate encode supports one tile only",
                ));
            }
        }
    }
    if options.format == OutputFormat::J2kCodestream && !options.metadata.is_empty() {
        return Err(unsupported(
            UnsupportedFeature::ContainerBox,
            "raw J2K codestream encode cannot carry JP2 metadata records",
        ));
    }

    Ok(())
}

#[cfg(feature = "std")]
fn validate_encode_image_info(info: &ImageInfo) -> Result<()> {
    if !matches!(info.components, 1 | 3) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "baseline encode supports grayscale and RGB images only",
        ));
    }
    if !matches!(
        (info.components, info.color_model),
        (1, ColorModel::Grayscale | ColorModel::Unknown)
            | (3, ColorModel::Rgb | ColorModel::Unknown)
    ) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "baseline encode supports grayscale or RGB color models only",
        ));
    }
    if info.sample_format.signed {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "baseline encode supports unsigned samples only",
        ));
    }
    if info.sample_format.bits_per_sample > 8
        && info.sample_format.byte_order != Some(SampleEndian::Little)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "baseline encode accepts 16-bit sample buffers as SampleFormat::U16_LE only",
        ));
    }
    if !(8..=16).contains(&info.sample_format.bits_per_sample) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "baseline encode supports unsigned precision in 8..=16",
        ));
    }

    Ok(())
}

#[cfg(feature = "std")]
fn validate_htj2k_encode_image_info(info: &ImageInfo) -> Result<()> {
    if !matches!(info.components, 1 | 3) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "HTJ2K encode supports grayscale and RGB images only",
        ));
    }
    if !matches!(
        (info.components, info.color_model),
        (1, ColorModel::Grayscale | ColorModel::Unknown)
            | (3, ColorModel::Rgb | ColorModel::Unknown)
    ) {
        return Err(unsupported(
            UnsupportedFeature::ColorModel,
            "HTJ2K encode supports grayscale or RGB color models only",
        ));
    }
    if info.sample_format.signed || !(8..=16).contains(&info.sample_format.bits_per_sample) {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "HTJ2K encode supports unsigned precision in 8..=16",
        ));
    }
    if info.sample_format.bits_per_sample > 8
        && info.sample_format.byte_order != Some(SampleEndian::Little)
    {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "HTJ2K multi-byte input requires little-endian u16 storage",
        ));
    }
    Ok(())
}

#[cfg(feature = "std")]
fn image_info(image: ImageView<'_>) -> &ImageInfo {
    match image {
        ImageView::Planar { info, .. } | ImageView::Interleaved { info, .. } => info,
    }
}

#[cfg(feature = "std")]
fn bytes_per_sample(sample_format: SampleFormat) -> Result<usize> {
    match (sample_format.bits_per_sample, sample_format.signed) {
        (1..=8, false) => Ok(1),
        (9..=16, false) => Ok(2),
        _ => Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "baseline encode accepts unsigned byte-addressable samples up to 16 bits",
        )),
    }
}

#[cfg(feature = "std")]
fn checked_row_bytes(width: u32, components: u16, bytes_per_sample: usize) -> Result<usize> {
    (width as usize)
        .checked_mul(usize::from(components))
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or_else(sample_size_overflow)
}

#[cfg(feature = "std")]
fn checked_byte_slice(input: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    let end = offset.checked_add(len).ok_or_else(sample_size_overflow)?;
    input.get(offset..end).ok_or(J2kError::BufferTooSmall {
        required: end,
        provided: input.len(),
    })
}

#[cfg(feature = "std")]
fn write_jp2_encode_output(
    info: &ImageInfo,
    codestream: &[u8],
    options: &EncodeOptions,
    output: &mut Vec<u8>,
) -> Result<()> {
    write_baseline_container_header(info, container::ContainerKind::Jp2, output)?;
    write_jp2_metadata_records(output, &options.metadata)?;
    container::write_contiguous_codestream_box(output, codestream).map_err(map_container_error)
}

#[cfg(feature = "std")]
fn write_jph_encode_output(
    info: &ImageInfo,
    codestream: &[u8],
    output: &mut Vec<u8>,
) -> Result<()> {
    write_baseline_container_header(info, container::ContainerKind::Jph, output)?;
    container::write_contiguous_codestream_box(output, codestream).map_err(map_container_error)
}

#[cfg(feature = "std")]
fn write_baseline_container_header(
    info: &ImageInfo,
    kind: container::ContainerKind,
    output: &mut Vec<u8>,
) -> Result<()> {
    container::write_signature_box(output).map_err(map_container_error)?;
    container::write_file_type_box(output, kind, 0, &[]).map_err(map_container_error)?;

    let mut header_children = Vec::new();
    container::write_image_header_box(
        &mut header_children,
        container::ImageHeaderBox {
            width: info.width,
            height: info.height,
            components: info.components,
            bits_per_component: info.sample_format.bits_per_sample - 1,
            compression_type: 7,
            unknown_color_space: false,
            intellectual_property: false,
        },
    )
    .map_err(map_container_error)?;
    container::write_color_specification_box(
        &mut header_children,
        container::ColorSpecificationBox {
            method: container::ColorSpecificationMethod::Enumerated,
            precedence: 0,
            approximation: 0,
            enumerated_color_space: Some(match info.components {
                1 => container::EnumeratedColorSpace::Greyscale,
                3 => container::EnumeratedColorSpace::SRgb,
                _ => container::EnumeratedColorSpace::Unknown(0),
            }),
        },
    )
    .map_err(map_container_error)?;
    container::write_jp2_header_box(output, &header_children).map_err(map_container_error)
}

#[cfg(feature = "std")]
fn write_jp2_metadata_records(output: &mut Vec<u8>, records: &[MetadataRecord]) -> Result<()> {
    for record in records {
        match record.kind {
            MetadataKind::Xml => {
                container::write_box(output, container::boxes::XML, &record.bytes)
                    .map_err(map_container_error)?;
            }
            MetadataKind::Uuid => {
                container::write_box(output, container::boxes::UUID, &record.bytes)
                    .map_err(map_container_error)?;
            }
            MetadataKind::UnknownBox => {
                let box_type = record
                    .label
                    .as_deref()
                    .and_then(fourcc_from_label)
                    .ok_or_else(|| {
                        unsupported(
                            UnsupportedFeature::ContainerBox,
                            "unknown JP2 metadata records require a four-byte box label",
                        )
                    })?;
                container::write_box(output, box_type, &record.bytes)
                    .map_err(map_container_error)?;
            }
            MetadataKind::UnknownMarker => {
                return Err(unsupported(
                    UnsupportedFeature::MarkerSegment,
                    "codestream marker metadata cannot be written through baseline JP2 encode",
                ));
            }
        }
    }

    Ok(())
}

#[cfg(feature = "std")]
fn fourcc_from_label(label: &str) -> Option<container::FourCc> {
    let bytes = label.as_bytes();
    if bytes.len() != 4 {
        return None;
    }
    let mut value = [0_u8; 4];
    value.copy_from_slice(bytes);
    Some(container::FourCc::new(value))
}

/// Structured operation failures shared by the application API.
///
/// Match variants and structured fields rather than diagnostic strings. Multiple
/// simultaneous defects have no stable precedence. Errors alone make no general
/// unchanged-output guarantee; publication contracts are profile-specific.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum J2kError {
    /// Invalid caller description or option.
    InvalidParameter {
        /// Contextual parameter identifier.
        parameter: &'static str,
        /// Human-readable explanation.
        message: &'static str,
    },
    /// Malformed structure or reconstructed data.
    InvalidInput {
        /// Byte position when the operation can attribute one.
        offset: Option<u64>,
        /// Human-readable explanation.
        message: String,
    },
    /// Positioned-source read failure with byte-range context.
    Source {
        /// Requested source offset in bytes.
        offset: u64,
        /// Requested byte count.
        requested: u64,
        /// Available byte count reported at this failure.
        available: u64,
        /// Human-readable explanation.
        message: String,
    },
    /// Incomplete input for the attempted operation.
    TruncatedInput {
        /// Additional bytes required at this failure, not a whole-file predictor.
        needed: usize,
        /// Bytes remaining at this failure.
        remaining: usize,
    },
    /// Input feature or request combination outside the implemented route.
    Unsupported {
        /// Broad category, not a complete support matrix.
        feature: UnsupportedFeature,
        /// Human-readable explanation.
        detail: String,
    },
    /// Declared caller byte storage is insufficient.
    BufferTooSmall {
        /// Minimum required bytes for the attempted operation.
        required: usize,
        /// Bytes supplied by the caller.
        provided: usize,
    },
    /// The request exceeds a caller-selected [`DecodeLimits`] budget. It is
    /// reported before decode work or output allocation begins.
    LimitExceeded {
        /// Name of the exceeded [`DecodeLimits`] field.
        limit: &'static str,
        /// Amount the request needs, saturating at `u64::MAX`.
        requested: u64,
        /// Caller-selected maximum.
        maximum: u64,
    },
    /// An internal consistency check failed; report a reproducible case.
    InternalInvariant {
        /// Human-readable explanation.
        message: String,
    },
}

impl fmt::Display for J2kError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParameter { parameter, message } => {
                write!(f, "invalid parameter `{parameter}`: {message}")
            }
            Self::InvalidInput { offset, message } => match offset {
                Some(offset) => write!(f, "invalid input at byte {offset}: {message}"),
                None => write!(f, "invalid input: {message}"),
            },
            Self::Source {
                offset,
                requested,
                available,
                message,
            } => write!(
                f,
                "source I/O failure at byte {offset}: requested {requested} bytes, available {available} ({message})"
            ),
            Self::TruncatedInput { needed, remaining } => write!(
                f,
                "truncated input: needed at least {needed} more bytes, had {remaining}"
            ),
            Self::Unsupported { feature, detail } => {
                write!(f, "unsupported {feature:?}: {detail}")
            }
            Self::BufferTooSmall { required, provided } => write!(
                f,
                "buffer too small: required at least {required} bytes, provided {provided}"
            ),
            Self::LimitExceeded {
                limit,
                requested,
                maximum,
            } => write!(
                f,
                "decode limit `{limit}` exceeded: request needs {requested}, maximum {maximum}"
            ),
            Self::InternalInvariant { message } => {
                write!(f, "internal invariant failed: {message}")
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for J2kError {}

fn unsupported(feature: UnsupportedFeature, detail: impl Into<String>) -> J2kError {
    J2kError::Unsupported {
        feature,
        detail: detail.into(),
    }
}

fn map_container_error(error: container::ContainerError) -> J2kError {
    match error {
        container::ContainerError::TruncatedInput {
            needed, remaining, ..
        } => J2kError::TruncatedInput {
            needed: needed.saturating_sub(remaining),
            remaining,
        },
        container::ContainerError::Unsupported { message, .. } => {
            unsupported(UnsupportedFeature::InputFormat, message)
        }
        container::ContainerError::InvalidBox {
            offset, message, ..
        } => J2kError::InvalidInput {
            offset: offset.map(|value| value as u64),
            message,
        },
        container::ContainerError::SizeOverflow => J2kError::InvalidInput {
            offset: None,
            message: "container size overflowed parser limits".into(),
        },
    }
}

fn map_codestream_error(error: codestream::CodestreamError) -> J2kError {
    match error {
        codestream::CodestreamError::Source {
            offset,
            requested,
            available,
            message,
        } => J2kError::Source {
            offset,
            requested,
            available,
            message,
        },
        codestream::CodestreamError::TruncatedInput {
            needed, remaining, ..
        } => J2kError::TruncatedInput {
            needed: needed.saturating_sub(remaining),
            remaining,
        },
        codestream::CodestreamError::InvalidMarker {
            offset, message, ..
        } => J2kError::InvalidInput {
            offset: offset.map(|value| value as u64),
            message: message.into(),
        },
        codestream::CodestreamError::Unsupported {
            construct, message, ..
        } => unsupported(unsupported_feature_from_construct(construct), message),
        codestream::CodestreamError::SizeOverflow => J2kError::InvalidInput {
            offset: None,
            message: "codestream size overflowed parser limits".into(),
        },
    }
}

fn map_codestream_error_at(error: codestream::CodestreamError, base_offset: usize) -> J2kError {
    match map_codestream_error(error) {
        J2kError::InvalidInput { offset, message } => J2kError::InvalidInput {
            offset: Some(
                u64::try_from(base_offset)
                    .unwrap_or(u64::MAX)
                    .saturating_add(offset.unwrap_or(0)),
            ),
            message,
        },
        error => error,
    }
}

fn metadata_from_container(
    input: &[u8],
    container: container::Container,
    options: &InspectOptions,
) -> Result<(Metadata, GeneralPart1Inspection)> {
    let format = match container.kind {
        container::ContainerKind::Jp2 => InputFormat::Jp2,
        container::ContainerKind::Jph => InputFormat::Jph,
    };
    let primary_codestream = container
        .primary_codestream(input)
        .map_err(map_container_error)?;
    let parsed_codestream = match container.kind {
        container::ContainerKind::Jp2 => match primary_codestream {
            Some(bytes) => {
                let codestream = codestream::parse(bytes).map_err(map_codestream_error)?;
                #[cfg(feature = "std")]
                codestream::validate_part15_packet_signalling(bytes, &codestream)
                    .map_err(map_codestream_error)?;
                Some(codestream)
            }
            None => None,
        },
        container::ContainerKind::Jph => validate_jph_codestreams(input, &container)?,
    };
    if let Some(codestream) = &parsed_codestream {
        validate_container_header_against_siz(&container, codestream)?;
    }
    let image = image_info_from_container(&container);
    let unsupported_presentation = unsupported_container_presentation(
        input,
        &container,
        primary_codestream.zip(parsed_codestream.as_ref()),
    )?;
    let mut support = if !options.classify_support {
        SupportStatus::Unknown {
            detail: "support classification was not requested".into(),
        }
    } else if let Some((feature, detail)) = unsupported_presentation {
        SupportStatus::Unsupported { feature, detail }
    } else if jp2_presentation::prepare(
        input,
        &container,
        primary_codestream.zip(parsed_codestream.as_ref()),
    )?
    .is_some()
    {
        SupportStatus::Supported
    } else {
        match (&container.kind, &parsed_codestream) {
            (container::ContainerKind::Jph, Some(codestream))
                if codestream.kind != codestream::CodestreamKind::Htj2k =>
            {
                SupportStatus::Unsupported {
                    feature: UnsupportedFeature::InputFormat,
                    detail: "JPH containers must carry an HTJ2K codestream for the current decode subset"
                        .into(),
                }
            }
            (_, Some(codestream)) => support_from_codestream(codestream, primary_codestream, false),
            (_, None) => SupportStatus::Unknown {
                detail: "container parsed without a contiguous codestream box".into(),
            },
        }
    };
    // A JP2 file that every established route refuses may still render
    // through the general Part 1 path; the admission is kept for the decode.
    let mut general = GeneralPart1Inspection::NotAttempted;
    if let (SupportStatus::Unsupported { .. }, Some(bytes), Some(codestream)) =
        (&support, primary_codestream, &parsed_codestream)
    {
        general = general_presentation::classify_jp2(input, &container, bytes, codestream);
        if matches!(general, GeneralPart1Inspection::Admitted(_)) {
            support = SupportStatus::Supported;
        }
    }
    let records = if options.preserve_raw_metadata {
        container
            .metadata
            .iter()
            .map(|record| MetadataRecord {
                kind: match record.kind {
                    container::MetadataBoxKind::Xml => MetadataKind::Xml,
                    container::MetadataBoxKind::Uuid => MetadataKind::Uuid,
                    container::MetadataBoxKind::Unknown => MetadataKind::UnknownBox,
                },
                label: Some(record.box_type.as_ascii_lossy()),
                bytes: record.data.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok((
        Metadata {
            format,
            image,
            codestream: parsed_codestream
                .as_ref()
                .map(codestream_info_from_codestream),
            container: Some(ContainerInfo {
                brand: Some(container.file_type.brand.as_ascii_lossy()),
                compatible_brands: container
                    .file_type
                    .compatible_brands
                    .iter()
                    .map(|brand| brand.as_ascii_lossy())
                    .collect(),
                codestream_count: container.codestreams.len() as u32,
            }),
            support,
            records,
        },
        general,
    ))
}

fn validate_jph_codestreams(
    input: &[u8],
    container: &container::Container,
) -> Result<Option<codestream::Codestream>> {
    let mut first = None;
    for (index, record) in container.codestreams.iter().enumerate() {
        let end = record
            .data_offset
            .checked_add(record.data_len)
            .ok_or_else(|| J2kError::InvalidInput {
                offset: Some(record.data_offset as u64),
                message: "JPH codestream box length overflowed parser limits".into(),
            })?;
        let bytes = input
            .get(record.data_offset..end)
            .ok_or_else(|| J2kError::InvalidInput {
                offset: Some(record.data_offset as u64),
                message: "JPH codestream box exceeds the container input".into(),
            })?;
        let parsed = codestream::parse(bytes)
            .map_err(|error| map_codestream_error_at(error, record.data_offset))?;
        if parsed.kind != codestream::CodestreamKind::Htj2k {
            return Err(J2kError::InvalidInput {
                offset: Some(record.data_offset as u64),
                message: alloc::format!(
                    "JPH contiguous codestream box {index} does not contain an HTJ2K codestream"
                ),
            });
        }
        let terminal_eoc = parsed
            .markers
            .last()
            .filter(|segment| segment.marker == codestream::Marker::Eoc);
        if terminal_eoc.is_none_or(|segment| segment.offset.checked_add(2) != Some(bytes.len())) {
            let relative = terminal_eoc.map_or(bytes.len(), |segment| segment.offset);
            return Err(J2kError::InvalidInput {
                offset: Some(record.data_offset.saturating_add(relative) as u64),
                message: alloc::format!(
                    "JPH contiguous codestream box {index} must contain one complete HTJ2K codestream ending at EOC"
                ),
            });
        }
        #[cfg(feature = "std")]
        codestream::validate_part15_packet_signalling(bytes, &parsed)
            .map_err(|error| map_codestream_error_at(error, record.data_offset))?;
        if first.is_none() {
            first = Some(parsed);
        }
    }
    Ok(first)
}

fn unsupported_container_presentation(
    input: &[u8],
    container: &container::Container,
    primary_codestream: Option<(&[u8], &codestream::Codestream)>,
) -> Result<Option<(UnsupportedFeature, String)>> {
    match jp2_presentation::prepare(input, container, primary_codestream) {
        Ok(Some(_)) => return Ok(None),
        Err(J2kError::Unsupported { feature, detail }) => return Ok(Some((feature, detail))),
        Err(error) => return Err(error),
        Ok(None) => {}
    }
    let name = match container.kind {
        container::ContainerKind::Jp2 => "JP2",
        container::ContainerKind::Jph => "JPH",
    };
    if container.kind == container::ContainerKind::Jph && container.codestreams.len() > 1 {
        return Ok(Some((
            UnsupportedFeature::ContainerBox,
            "multiple-codestream JPH composition is not implemented".into(),
        )));
    }
    let Some(header) = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
    else {
        return Ok(None);
    };
    let header_end = header
        .data_offset
        .checked_add(header.data_len)
        .ok_or_else(|| J2kError::InvalidInput {
            offset: None,
            message: "container size overflowed parser limits".into(),
        })?;
    if let Some(record) = container.boxes.iter().find(|record| {
        record.header_offset >= header.data_offset
            && record.header_offset < header_end
            && matches!(
                record.box_type,
                container::boxes::PALETTE
                    | container::boxes::COMPONENT_MAPPING
                    | container::boxes::CHANNEL_DEFINITION
            )
    }) {
        return Ok(Some((
            UnsupportedFeature::ContainerBox,
            alloc::format!(
                "{name} `{}` presentation is not implemented; palette, component mapping, and channel definition remain fail-closed",
                record.box_type
            ),
        )));
    }
    if container.color_specification.is_none() {
        return Ok(Some((
            UnsupportedFeature::ColorModel,
            alloc::format!(
                "{name} colourspace is unspecified; rendered colour interpretation is not implemented"
            ),
        )));
    }
    if let Some(colour) = container.color_specification {
        let detail = match (colour.method, colour.enumerated_color_space) {
            (
                container::ColorSpecificationMethod::Enumerated,
                Some(
                    container::EnumeratedColorSpace::SRgb
                    | container::EnumeratedColorSpace::Greyscale,
                ),
            ) => None,
            (
                container::ColorSpecificationMethod::Enumerated,
                Some(container::EnumeratedColorSpace::SYcc),
            ) if container.kind == container::ContainerKind::Jp2
                && primary_codestream.is_some_and(|(bytes, codestream)| {
                    is_bounded_jp2_sycc_420_profile(container, bytes, codestream)
                }) =>
            {
                None
            }
            (
                container::ColorSpecificationMethod::Enumerated,
                Some(container::EnumeratedColorSpace::SYcc),
            ) => Some(
                "sYCC rendered output is limited to the bounded direct unsigned 8-bit JP2 4:2:0 profile",
            ),
            _ => Some(
                "ICC, vendor, reserved, and unrecognised colour metadata is not implemented for rendered output",
            ),
        };
        if let Some(detail) = detail {
            return Ok(Some((UnsupportedFeature::ColorModel, detail.into())));
        }
    }
    Ok(None)
}

fn is_bounded_jp2_sycc_420_profile(
    container: &container::Container,
    codestream_bytes: &[u8],
    codestream: &codestream::Codestream,
) -> bool {
    if container.kind != container::ContainerKind::Jp2
        || container.codestreams.len() != 1
        || container.image_header.is_none_or(|header| {
            header.components != 3
                || header.width == 0
                || header.height == 0
                || header.width != codestream.image_width()
                || header.height != codestream.image_height()
        })
        || container.color_specification.is_none_or(|colour| {
            colour.method != container::ColorSpecificationMethod::Enumerated
                || colour.enumerated_color_space != Some(container::EnumeratedColorSpace::SYcc)
        })
        || container
            .component_sample_formats()
            .is_none_or(|components| {
                components.len() != 3
                    || components
                        .iter()
                        .any(|component| component.bits_per_sample != 8 || component.signed)
            })
        || codestream.siz.components.as_slice()
            != [
                codestream::ComponentParameters {
                    bits_per_sample: 8,
                    signed: false,
                    horizontal_separation: 1,
                    vertical_separation: 1,
                },
                codestream::ComponentParameters {
                    bits_per_sample: 8,
                    signed: false,
                    horizontal_separation: 2,
                    vertical_separation: 2,
                },
                codestream::ComponentParameters {
                    bits_per_sample: 8,
                    signed: false,
                    horizontal_separation: 2,
                    vertical_separation: 2,
                },
            ]
        || codestream
            .uniform_effective_coding_style()
            .is_none_or(|style| style.multiple_component_transform)
        || !codestream::is_supported_part1_native_subsampled_component_profile(codestream)
    {
        return false;
    }

    let Some(header) = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
    else {
        return false;
    };
    let Some(header_end) = header.data_offset.checked_add(header.data_len) else {
        return false;
    };
    let mut colour_count = 0_u8;
    for record in container.boxes.iter().filter(|record| {
        record.header_offset >= header.data_offset && record.header_offset < header_end
    }) {
        if record.box_type == container::boxes::COLOR_SPECIFICATION {
            colour_count = colour_count.saturating_add(1);
        }
        if matches!(
            record.box_type,
            container::boxes::PALETTE
                | container::boxes::COMPONENT_MAPPING
                | container::boxes::CHANNEL_DEFINITION
        ) {
            return false;
        }
    }
    if colour_count != 1 {
        return false;
    }

    let mut registration = codestream
        .markers
        .iter()
        .filter(|segment| segment.marker == codestream::Marker::Crg);
    let Some(segment) = registration.next() else {
        return true;
    };
    if registration.next().is_some() || segment.data_len != 12 {
        return false;
    }
    let Some(end) = segment.data_offset.checked_add(segment.data_len) else {
        return false;
    };
    codestream_bytes
        .get(segment.data_offset..end)
        .is_some_and(|registration| registration.iter().all(|byte| *byte == 0))
}

/// Admit direct high-precision greyscale only when rendered output is the
/// native reconstructed plane with presentation ownership removed. No sample
/// shift, scaling, clipping, rounding or narrowing occurs at this boundary.
///
/// ISO/IEC 15444-1:2024, Annex A, A.5.1 and Tables A.9 and A.11, Annex B,
/// B.1–B.2, Annex G, G.1–G.1.2, and Annex I, I.3.5 and I.5.3.1–I.5.3.3,
/// I.5.3.5–I.5.3.6 provide the structural and presentation authority. The
/// reviewed retrieval revision was `34e5d1639b9f121807e620c001893ca9d2c8f977`
/// (reviewed bundle `1a7a03799078b476bf38e91786b979059b4c533d`).
fn is_bounded_jp2_high_precision_greyscale_profile(
    container: &container::Container,
    codestream_bytes: &[u8],
    codestream: &codestream::Codestream,
) -> bool {
    if container.kind != container::ContainerKind::Jp2
        || container.codestreams.len() != 1
        || container.image_header.is_none_or(|header| {
            header.components != 1
                || header.width == 0
                || header.height == 0
                || header.width != codestream.image_width()
                || header.height != codestream.image_height()
        })
        || container.color_specification.is_none_or(|colour| {
            colour.method != container::ColorSpecificationMethod::Enumerated
                || colour.enumerated_color_space != Some(container::EnumeratedColorSpace::Greyscale)
        })
        || container
            .component_sample_formats()
            .is_none_or(|components| {
                components.as_slice().first().is_none_or(|component| {
                    components.len() != 1
                        || !(9..=16).contains(&component.bits_per_sample)
                        || component.signed
                })
            })
        || codestream
            .siz
            .components
            .as_slice()
            .first()
            .is_none_or(|component| {
                codestream.siz.components.len() != 1
                    || !(9..=16).contains(&component.bits_per_sample)
                    || component.signed
                    || component.horizontal_separation != 1
                    || component.vertical_separation != 1
            })
        || codestream.siz.image_origin_x != 0
        || codestream.siz.image_origin_y != 0
        || codestream.siz.tile_origin_x != 0
        || codestream.siz.tile_origin_y != 0
        || codestream.siz.tile_count_x().ok() != Some(1)
        || codestream.siz.tile_count_y().ok() != Some(1)
        || codestream
            .uniform_effective_coding_style()
            .is_none_or(|style| {
                style.multiple_component_transform
                    || style.decomposition_levels != 0
                    || style.transform != codestream::WaveletTransform::Reversible53
            })
        || !codestream::is_supported_part1_high_bit_depth_component_profile(codestream)
        || codestream
            .markers
            .iter()
            .any(|segment| segment.marker == codestream::Marker::Crg)
    {
        return false;
    }

    let Some(header) = container
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)
    else {
        return false;
    };
    let Some(header_end) = header.data_offset.checked_add(header.data_len) else {
        return false;
    };
    let mut colour_count = 0_u8;
    for record in container.boxes.iter().filter(|record| {
        record.header_offset >= header.data_offset && record.header_offset < header_end
    }) {
        if record.box_type == container::boxes::COLOR_SPECIFICATION {
            colour_count = colour_count.saturating_add(1);
        }
        if matches!(
            record.box_type,
            container::boxes::PALETTE
                | container::boxes::COMPONENT_MAPPING
                | container::boxes::CHANNEL_DEFINITION
        ) {
            return false;
        }
    }
    colour_count == 1 && codestream_bytes.starts_with(&[0xff, 0x4f])
}

fn validate_container_header_against_siz(
    container: &container::Container,
    codestream: &codestream::Codestream,
) -> Result<()> {
    let name = match container.kind {
        container::ContainerKind::Jp2 => "JP2",
        container::ContainerKind::Jph => "JPH",
    };
    let image_header = container
        .image_header
        .ok_or_else(|| J2kError::InvalidInput {
            offset: None,
            message: alloc::format!("{name} header box is missing its image header"),
        })?;
    let image_record =
        jp2_child_record(container, container::boxes::IMAGE_HEADER).ok_or_else(|| {
            J2kError::InvalidInput {
                offset: None,
                message: alloc::format!("{name} image header location is unavailable"),
            }
        })?;
    let mismatch = |field_offset: usize, message: String| J2kError::InvalidInput {
        offset: Some((image_record.data_offset + field_offset) as u64),
        message,
    };

    if image_header.height != codestream.image_height() {
        return Err(mismatch(
            0,
            alloc::format!(
                "{name} image header height does not match the first codestream SIZ marker"
            ),
        ));
    }
    if image_header.width != codestream.image_width() {
        return Err(mismatch(
            4,
            alloc::format!(
                "{name} image header width does not match the first codestream SIZ marker"
            ),
        ));
    }
    if image_header.components != codestream.siz.component_count() {
        return Err(mismatch(
            8,
            alloc::format!(
                "{name} image header component count does not match the first codestream SIZ marker"
            ),
        ));
    }

    if image_header.bits_per_component == 255 {
        let bits = container.bits_per_component.as_ref().ok_or_else(|| {
            mismatch(
                10,
                alloc::format!("{name} varying precision is missing component entries"),
            )
        })?;
        let bits_record = jp2_child_record(container, container::boxes::BITS_PER_COMPONENT)
            .ok_or_else(|| {
                mismatch(
                    10,
                    alloc::format!("{name} bits-per-component location is unavailable"),
                )
            })?;
        for (index, (header_component, siz_component)) in bits
            .components
            .iter()
            .zip(&codestream.siz.components)
            .enumerate()
        {
            if header_component.bits_per_sample != siz_component.bits_per_sample
                || header_component.signed != siz_component.signed
            {
                return Err(J2kError::InvalidInput {
                    offset: Some((bits_record.data_offset + index) as u64),
                    message: alloc::format!(
                        "{name} bits-per-component entry {index} does not match the first codestream SIZ marker"
                    ),
                });
            }
        }
    } else {
        let header_format = image_header.sample_format().ok_or_else(|| {
            mismatch(
                10,
                alloc::format!("{name} image header precision is invalid"),
            )
        })?;
        if codestream.siz.components.iter().any(|component| {
            component.bits_per_sample != header_format.bits_per_sample
                || component.signed != header_format.signed
        }) {
            return Err(mismatch(
                10,
                alloc::format!(
                    "{name} image header precision and signedness do not match every first-codestream SIZ component"
                ),
            ));
        }
    }
    Ok(())
}

fn jp2_child_record(
    parsed: &container::Container,
    box_type: container::FourCc,
) -> Option<&container::BoxRecord> {
    let header = parsed
        .boxes
        .iter()
        .find(|record| record.box_type == container::boxes::JP2_HEADER)?;
    let header_end = header.data_offset.checked_add(header.data_len)?;
    parsed.boxes.iter().find(|record| {
        record.box_type == box_type
            && record.header_offset >= header.data_offset
            && record.header_offset < header_end
    })
}

fn metadata_from_codestream(
    input: &[u8],
    codestream: codestream::Codestream,
    options: &InspectOptions,
) -> (Metadata, GeneralPart1Inspection) {
    let format = match codestream.kind {
        codestream::CodestreamKind::J2k => InputFormat::J2kCodestream,
        codestream::CodestreamKind::Htj2k => InputFormat::Htj2kCodestream,
    };
    let image = image_info_from_codestream(&codestream);
    let mut general = None;
    let support = if options.classify_support {
        support_from_codestream_with_general(&codestream, Some(input), true, &mut general)
    } else {
        SupportStatus::Unknown {
            detail: "support classification was not requested".into(),
        }
    };

    let metadata = Metadata {
        format,
        image,
        codestream: Some(codestream_info_from_codestream(&codestream)),
        container: None,
        support,
        records: Vec::new(),
    };
    let general = match general {
        None => GeneralPart1Inspection::NotAttempted,
        Some(None) => GeneralPart1Inspection::Refused,
        Some(Some(admission)) => {
            GeneralPart1Inspection::Admitted(Box::new((codestream, admission)))
        }
    };
    (metadata, general)
}

fn codestream_info_from_codestream(codestream: &codestream::Codestream) -> CodestreamInfo {
    let coding_style = codestream.uniform_effective_coding_style();
    CodestreamInfo {
        kind: CodestreamKind::from_codestream(codestream.kind),
        tile_grid: Some(TileGrid {
            tile_width: codestream.siz.tile_width,
            tile_height: codestream.siz.tile_height,
            tile_origin_x: codestream.siz.tile_origin_x,
            tile_origin_y: codestream.siz.tile_origin_y,
        }),
        progression_order: coding_style
            .map(|coding_style| progression_order_from_codestream(coding_style.progression_order)),
        transform: coding_style
            .map(|coding_style| transform_from_codestream(coding_style.transform)),
        entropy_coder: Some(match codestream.kind {
            codestream::CodestreamKind::J2k => EntropyCoder::ClassicTier1,
            codestream::CodestreamKind::Htj2k => EntropyCoder::HtBlockCoding,
        }),
    }
}

fn support_from_codestream(
    codestream: &codestream::Codestream,
    bytes: Option<&[u8]>,
    raw_codestream: bool,
) -> SupportStatus {
    support_from_codestream_with_general(codestream, bytes, raw_codestream, &mut None)
}

/// [`support_from_codestream`], setting `general` to the general Part 1
/// admission's outcome when classification reaches it.
fn support_from_codestream_with_general(
    codestream: &codestream::Codestream,
    bytes: Option<&[u8]>,
    raw_codestream: bool,
    general: &mut Option<Option<codestream::GeneralPart1Admission>>,
) -> SupportStatus {
    #[cfg(feature = "std")]
    if codestream.kind == codestream::CodestreamKind::Htj2k
        && let Some(bytes) = bytes
    {
        if codestream::is_htj2k_native_component_grid_profile(bytes, codestream) {
            return if raw_codestream {
                SupportStatus::Supported
            } else {
                SupportStatus::Unsupported {
                    feature: UnsupportedFeature::InputFormat,
                    detail: "native HTJ2K component-grid decode is limited to a raw codestream"
                        .into(),
                }
            };
        }
        if codestream::ht_lossy::is_profile(bytes, codestream) {
            return SupportStatus::Supported;
        }
        let native =
            match codestream::htj2k_lossless_profile_unsupported_construct(bytes, codestream) {
                None => return SupportStatus::Supported,
                Some((construct, detail)) => SupportStatus::Unsupported {
                    feature: unsupported_feature_from_construct(construct),
                    detail,
                },
            };
        // The general Part 1 path decodes raw HTONLY codestreams in component
        // mode once every native HTJ2K route has refused them.
        if raw_codestream {
            let admission = admit_general_part1_codestream(bytes, codestream);
            let admitted = admission.is_some();
            *general = Some(admission);
            if admitted {
                return SupportStatus::Supported;
            }
        }
        return native;
    }

    if codestream.kind == codestream::CodestreamKind::J2k
        && bytes.is_some_and(codestream::is_algorithmic_baseline_profile)
    {
        return SupportStatus::Supported;
    }
    // The general Part 1 path decodes raw codestreams in component mode.
    if codestream.kind == codestream::CodestreamKind::J2k
        && raw_codestream
        && let Some(bytes) = bytes
    {
        let admission = admit_general_part1_codestream(bytes, codestream);
        let admitted = admission.is_some();
        *general = Some(admission);
        if admitted {
            return SupportStatus::Supported;
        }
    }

    match codestream::unsupported_construct(codestream) {
        Some((construct, detail)) => SupportStatus::Unsupported {
            feature: unsupported_feature_from_construct(construct),
            detail,
        },
        None if codestream.kind == codestream::CodestreamKind::J2k => SupportStatus::Unsupported {
            feature: UnsupportedFeature::EntropyCoder,
            detail:
                "native Part 1 decode is limited to the structurally admitted algorithmic profiles"
                    .into(),
        },
        None => SupportStatus::Unsupported {
            feature: UnsupportedFeature::EntropyCoder,
            detail: "native HTJ2K decode is limited to the structurally admitted lossless profiles"
                .into(),
        },
    }
}

#[cfg(feature = "std")]
fn decode_algorithmic_htj2k(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<Option<Image>> {
    let mut workspace = Htj2kDecodeWorkspace::new();
    decode_algorithmic_htj2k_with_workspace(input, metadata, options, general, &mut workspace)
}

/// The native HTJ2K routes. A codestream that support classification
/// handed to the general Part 1 path, because every native route refused
/// it, is left to that path.
#[cfg(feature = "std")]
fn decode_algorithmic_htj2k_with_workspace(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
    general: &GeneralPart1Inspection,
    workspace: &mut Htj2kDecodeWorkspace,
) -> Result<Option<Image>> {
    if let Some(image) = ht_high_component::decode(input, options, workspace)? {
        return Ok(Some(image));
    }
    if !matches!(metadata.support, SupportStatus::Supported)
        || general_part1_admitted_htj2k(metadata, general)
    {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_htj2k_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let component_info = validate_htj2k_native_component_grid_request(input, metadata, options)?;
    if let Some(prepared) = codestream::prepare_htj2k_native_component_grid_decode(codestream_bytes)
        .map_err(map_codestream_error)?
    {
        let decoded = codestream::decode_prepared_htj2k_native_component_grid_owned_with_workspace(
            &prepared,
            &mut workspace.codestream,
        )
        .map_err(map_codestream_error)?;
        return decoded_baseline_to_image_with_component_info(decoded, options, component_info)
            .map(Some);
    }
    if let Some(decoded) = codestream::ht_lossy::decode_owned_with_workspace(
        codestream_bytes,
        &mut workspace.codestream,
    )
    .map_err(map_codestream_error)?
    {
        return decoded_baseline_to_image_with_component_info(decoded, options, component_info)
            .map(Some);
    }
    let Some(decoded) = codestream::decode_htj2k_lossless_owned_with_workspace(
        codestream_bytes,
        &mut workspace.codestream,
    )
    .map_err(map_codestream_error)?
    else {
        return Ok(None);
    };
    decoded_baseline_to_image_with_component_info(decoded, options, component_info).map(Some)
}

#[cfg(feature = "std")]
fn decode_htj2k_cleanup_vlc_output_probe_from_metadata(
    input: &[u8],
    metadata: &Metadata,
    workspace: &mut Htj2kDecodeWorkspace,
) -> Result<Option<Htj2kCleanupVlcOutputProbe>> {
    let Some(codestream_bytes) = primary_htj2k_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    if !metadata.support.permits_decode() {
        return Ok(None);
    }

    workspace
        .codestream
        .decode_cleanup_vlc_output_probe(codestream_bytes)
        .map_err(map_codestream_error)
        .map(|outcome| {
            outcome.map(|probe| Htj2kCleanupVlcOutputProbe {
                output_count: probe.output_count,
                significant_output_count: probe.significant_output_count,
                significant_refinement_slot_mask_low64: probe
                    .significant_refinement_slot_mask_low64,
                first_significant_output: probe.first_significant_output.map(|output| {
                    Htj2kCleanupVlcSignificantOutput {
                        refinement_slot: output.refinement_slot,
                        quad_slot: output.quad_slot,
                        magnitude_sign_bits: output.magnitude_sign_bits,
                        magnitude_sign_value: output.magnitude_sign_value,
                        embedded_magnitude_bit: output.embedded_magnitude_bit,
                        magnitude_exponent_reduction: output.magnitude_exponent_reduction,
                        ht_sign_magnitude_coefficient: output.ht_sign_magnitude_coefficient,
                        reversible_transfer_coefficient: output.reversible_transfer_coefficient,
                        reversible_transfer_sample: output.reversible_transfer_sample,
                    }
                }),
                coding_passes: probe.coding_passes,
                packet_missing_most_significant_bitplanes: probe
                    .packet_missing_most_significant_bitplanes,
                cleanup_bitplane: probe.cleanup_bitplane,
                materialized_coefficient_count: probe.materialized_coefficient_count,
                materialized_coefficient_prefix: probe.materialized_coefficient_prefix,
                ht_sign_magnitude_coefficient_prefix: probe.ht_sign_magnitude_coefficient_prefix,
                reversible_transfer_qcd_guard_bits: probe.reversible_transfer_qcd_guard_bits,
                reversible_transfer_qcd_exponent: probe.reversible_transfer_qcd_exponent,
                reversible_transfer_k_max: probe.reversible_transfer_k_max,
                reversible_transfer_shift: probe.reversible_transfer_shift,
                reversible_transfer_coefficient_prefix: probe
                    .reversible_transfer_coefficient_prefix,
                reversible_transfer_sign_magnitude_coefficient_prefix: probe
                    .reversible_transfer_sign_magnitude_coefficient_prefix,
                reversible_transfer_sample_prefix: probe.reversible_transfer_sample_prefix,
                reversible_transfer_nonzero_coefficient_slot_mask_low64: probe
                    .reversible_transfer_nonzero_coefficient_slot_mask_low64,
                first_vlc_lookup: Htj2kCleanupVlcFirstLookup {
                    context: probe.first_vlc_lookup.context,
                    zero_context_mel_event: probe.first_vlc_lookup.zero_context_mel_event,
                    prefix_bits_lsb: probe.first_vlc_lookup.prefix_bits_lsb,
                    table_word: probe.first_vlc_lookup.table_word,
                    gated_table_word: probe.first_vlc_lookup.gated_table_word,
                    codeword_vlc_bits: probe.first_vlc_lookup.codeword_vlc_bits,
                    significance_bits: probe.first_vlc_lookup.significance_bits,
                    embedded_magnitude_bits: probe.first_vlc_lookup.embedded_magnitude_bits,
                    magnitude_exponent_reduction_bits: probe
                        .first_vlc_lookup
                        .magnitude_exponent_reduction_bits,
                    u_offset: probe.first_vlc_lookup.u_offset,
                    next_initial_context: probe.first_vlc_lookup.next_initial_context,
                },
                first_vlc_group: Htj2kCleanupVlcFirstGroup {
                    first_quad_present_count: probe.first_vlc_group.first_quad_present_count,
                    first_quad_present_mask: probe.first_vlc_group.first_quad_present_mask,
                    second_quad_present: probe.first_vlc_group.second_quad_present,
                    second_quad_present_count: probe.first_vlc_group.second_quad_present_count,
                    first_context: probe.first_vlc_group.first_context,
                    first_zero_context_mel_event: probe
                        .first_vlc_group
                        .first_zero_context_mel_event,
                    first_prefix_bits_lsb: probe.first_vlc_group.first_prefix_bits_lsb,
                    first_table_word: probe.first_vlc_group.first_table_word,
                    first_gated_table_word: probe.first_vlc_group.first_gated_table_word,
                    first_codeword_vlc_bits: probe.first_vlc_group.first_codeword_vlc_bits,
                    first_significance_bits: probe.first_vlc_group.first_significance_bits,
                    first_embedded_magnitude_bits: probe
                        .first_vlc_group
                        .first_embedded_magnitude_bits,
                    first_magnitude_exponent_reduction_bits: probe
                        .first_vlc_group
                        .first_magnitude_exponent_reduction_bits,
                    first_u_offset: probe.first_vlc_group.first_u_offset,
                    second_context: probe.first_vlc_group.second_context,
                    second_zero_context_mel_event: probe
                        .first_vlc_group
                        .second_zero_context_mel_event,
                    second_prefix_bits_lsb: probe.first_vlc_group.second_prefix_bits_lsb,
                    second_table_word: probe.first_vlc_group.second_table_word,
                    second_gated_table_word: probe.first_vlc_group.second_gated_table_word,
                    second_codeword_vlc_bits: probe.first_vlc_group.second_codeword_vlc_bits,
                    second_significance_bits: probe.first_vlc_group.second_significance_bits,
                    second_embedded_magnitude_bits: probe
                        .first_vlc_group
                        .second_embedded_magnitude_bits,
                    second_magnitude_exponent_reduction_bits: probe
                        .first_vlc_group
                        .second_magnitude_exponent_reduction_bits,
                    second_u_offset: probe.first_vlc_group.second_u_offset,
                    paired_uvlc_both_offsets_mel_event: probe
                        .first_vlc_group
                        .paired_uvlc_both_offsets_mel_event,
                    paired_uvlc_first: probe.first_vlc_group.paired_uvlc_first,
                    paired_uvlc_second: probe.first_vlc_group.paired_uvlc_second,
                    paired_uvlc_consumed_bits: probe.first_vlc_group.paired_uvlc_consumed_bits,
                    single_tail_u_value: probe.first_vlc_group.single_tail_u_value,
                },
                scratch_words: probe.scratch_words,
                cleanup_progress: probe.cleanup_progress,
                segment_bit_progress: probe.segment_bit_progress,
            })
        })
}

fn unsupported_feature_from_construct(
    construct: codestream::UnsupportedConstruct,
) -> UnsupportedFeature {
    match construct {
        codestream::UnsupportedConstruct::MarkerSegment
        | codestream::UnsupportedConstruct::Part2Capabilities => UnsupportedFeature::MarkerSegment,
        codestream::UnsupportedConstruct::ProgressionOrder => UnsupportedFeature::ProgressionOrder,
        codestream::UnsupportedConstruct::WaveletTransform => UnsupportedFeature::WaveletTransform,
        codestream::UnsupportedConstruct::EntropyCoder
        | codestream::UnsupportedConstruct::HtBlockDecode => UnsupportedFeature::EntropyCoder,
        codestream::UnsupportedConstruct::SamplePrecision
        | codestream::UnsupportedConstruct::ComponentCount
        | codestream::UnsupportedConstruct::ComponentSampling => {
            UnsupportedFeature::ComponentLayout
        }
        codestream::UnsupportedConstruct::MultipleTiles => UnsupportedFeature::PartialDecodeMode,
        codestream::UnsupportedConstruct::PacketDecode => UnsupportedFeature::MarkerSegment,
        codestream::UnsupportedConstruct::Tier1Decode => UnsupportedFeature::EntropyCoder,
        codestream::UnsupportedConstruct::Transform => UnsupportedFeature::WaveletTransform,
    }
}

fn image_info_from_codestream(codestream: &codestream::Codestream) -> Option<ImageInfo> {
    let sample_format = sample_format_from_codestream(codestream)?;
    let color_model = match codestream.siz.component_count() {
        1 => ColorModel::Grayscale,
        3 => ColorModel::Rgb,
        _ => ColorModel::Unknown,
    };
    ImageInfo::new(
        codestream.image_width(),
        codestream.image_height(),
        codestream.siz.component_count(),
        sample_format,
        color_model,
        ComponentLayout::Planar,
    )
    .ok()
}

fn sample_format_from_codestream(codestream: &codestream::Codestream) -> Option<SampleFormat> {
    let first = *codestream.siz.components.first()?;
    if codestream.siz.components.iter().any(|component| {
        component.bits_per_sample != first.bits_per_sample || component.signed != first.signed
    }) {
        return None;
    }
    let byte_order = if first.bits_per_sample <= 8 {
        None
    } else {
        Some(SampleEndian::Little)
    };
    SampleFormat::with_byte_order(first.bits_per_sample, first.signed, byte_order).ok()
}

fn progression_order_from_codestream(
    progression_order: codestream::ProgressionOrder,
) -> ProgressionOrder {
    match progression_order {
        codestream::ProgressionOrder::Lrcp => ProgressionOrder::Lrcp,
        codestream::ProgressionOrder::Rlcp => ProgressionOrder::Rlcp,
        codestream::ProgressionOrder::Rpcl => ProgressionOrder::Rpcl,
        codestream::ProgressionOrder::Pcrl => ProgressionOrder::Pcrl,
        codestream::ProgressionOrder::Cprl => ProgressionOrder::Cprl,
    }
}

fn transform_from_codestream(transform: codestream::WaveletTransform) -> WaveletTransform {
    match transform {
        codestream::WaveletTransform::Reversible53 => WaveletTransform::Reversible53,
        codestream::WaveletTransform::Irreversible97 => WaveletTransform::Irreversible97,
    }
}

fn image_info_from_container(container: &container::Container) -> Option<ImageInfo> {
    let image_header = container.image_header?;
    let sample_format = sample_format_from_container(container)?;
    ImageInfo::new(
        image_header.width,
        image_header.height,
        image_header.components,
        sample_format,
        color_model_from_container(container),
        ComponentLayout::Planar,
    )
    .ok()
}

fn sample_format_from_container(container: &container::Container) -> Option<SampleFormat> {
    let components = container.component_sample_formats()?;
    let first = *components.first()?;
    if components.iter().any(|component| *component != first) {
        return None;
    }
    let byte_order = if first.bits_per_sample <= 8 {
        None
    } else {
        Some(SampleEndian::Little)
    };
    SampleFormat::with_byte_order(first.bits_per_sample, first.signed, byte_order).ok()
}

fn color_model_from_container(container: &container::Container) -> ColorModel {
    let Some(color_specification) = container.color_specification else {
        return ColorModel::Unknown;
    };

    match color_specification.enumerated_color_space {
        Some(container::EnumeratedColorSpace::SRgb) => ColorModel::Rgb,
        Some(container::EnumeratedColorSpace::Greyscale) => ColorModel::Grayscale,
        Some(container::EnumeratedColorSpace::SYcc) => ColorModel::YCbCr,
        Some(container::EnumeratedColorSpace::Unknown(_)) | None => ColorModel::Unknown,
    }
}

fn require_supported_metadata(metadata: &Metadata) -> Result<()> {
    match &metadata.support {
        SupportStatus::Supported => Ok(()),
        SupportStatus::Unsupported { feature, detail } => {
            Err(unsupported(*feature, detail.clone()))
        }
        SupportStatus::Unknown { detail } => Err(unsupported(
            UnsupportedFeature::InputFormat,
            alloc::format!("input support is unknown: {detail}"),
        )),
    }
}

fn validate_partial_options(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<()> {
    validate_partial_options_without_support(metadata, options)?;
    require_supported_metadata(metadata)?;
    refuse_general_only_partial(input, metadata)
}

/// Keep the full-decode-then-crop partial route closed to inputs whose support
/// comes only from the general Part 1 admission.
///
/// The compatibility crop decodes the full image through the profile-scoped
/// routes, which refuse these inputs. Its typed refusal hands the request to
/// the general partial service instead ([`plan_general_part1_partial`]),
/// which serves regions, tiles, reductions, component selections and
/// quality-layer limits from the codestream.
fn refuse_general_only_partial(input: &[u8], metadata: &Metadata) -> Result<()> {
    if metadata.format != InputFormat::J2kCodestream
        || codestream::is_algorithmic_baseline_profile(input)
    {
        return Ok(());
    }
    let Ok(parsed) = codestream::parse(input) else {
        return Ok(());
    };
    if parsed.kind == codestream::CodestreamKind::J2k
        && codestream::is_general_part1_codestream(input, &parsed)
    {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "general Part 1 inputs are decoded by the general partial service, not by full decode and crop",
        ));
    }
    Ok(())
}

fn validate_partial_options_without_support(
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<()> {
    // Irreversible HT requests must use their independently admitted native
    // route above. Full-image support does not authorise the generic crop path.
    if metadata.codestream.as_ref().is_some_and(|stream| {
        stream.kind == CodestreamKind::Htj2k
            && stream.transform == Some(WaveletTransform::Irreversible97)
    }) {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "irreversible HT partial requests require an independently admitted native route",
        ));
    }
    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    match options.resolution {
        ResolutionLevel::Full => {}
        ResolutionLevel::Reduced { discard_levels: 0 } => {}
        ResolutionLevel::Reduced { .. } => {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "reduced-resolution decode is not implemented for this profile",
            ));
        }
    }

    if options.region.is_some() && options.tile.is_some() {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "combining tile and region decode requires packet-index semantics before support is enabled",
        ));
    }

    if let Some(region) = options.region {
        if region.width == 0 || region.height == 0 {
            return Err(J2kError::InvalidParameter {
                parameter: "region",
                message: "partial decode region dimensions must be greater than zero",
            });
        }
        let image = metadata.image.as_ref().ok_or_else(|| {
            unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "partial decode requires image dimensions from metadata inspection",
            )
        })?;
        let end_x = region
            .x
            .checked_add(region.width)
            .ok_or_else(sample_size_overflow)?;
        let end_y = region
            .y
            .checked_add(region.height)
            .ok_or_else(sample_size_overflow)?;
        if end_x > image.width || end_y > image.height {
            return Err(J2kError::InvalidParameter {
                parameter: "region",
                message: "partial decode region must fit inside the image bounds",
            });
        }
    }

    Ok(())
}

fn partial_output_region(metadata: &Metadata, options: &PartialDecodeOptions) -> Result<Region> {
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial decode requires image dimensions from metadata inspection",
        )
    })?;

    if let Some(region) = options.region {
        return Ok(region);
    }

    if let Some(tile) = options.tile {
        let grid = metadata
            .codestream
            .as_ref()
            .and_then(|codestream| codestream.tile_grid)
            .ok_or_else(|| {
                unsupported(
                    UnsupportedFeature::PartialDecodeMode,
                    "tile decode requires codestream tile-grid metadata",
                )
            })?;
        if grid.tile_width == 0 || grid.tile_height == 0 {
            return Err(J2kError::InvalidInput {
                offset: None,
                message: "codestream tile grid reported zero tile dimensions".into(),
            });
        }

        let tile_count_x = ceil_div_u32(image.width, grid.tile_width)?;
        let tile_count_y = ceil_div_u32(image.height, grid.tile_height)?;
        if tile.tile_x >= tile_count_x || tile.tile_y >= tile_count_y {
            return Err(J2kError::InvalidParameter {
                parameter: "tile",
                message: "requested tile is outside the codestream tile grid",
            });
        }
        if tile_count_x > 1 || tile_count_y > 1 {
            return Err(unsupported(
                UnsupportedFeature::PartialDecodeMode,
                "tile decode currently uses the full-decode adapter and is enabled only for single-tile inputs",
            ));
        }

        return Ok(Region {
            x: 0,
            y: 0,
            width: image.width,
            height: image.height,
        });
    }

    Ok(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    })
}

fn partial_component_indices(
    metadata: &Metadata,
    components: &ComponentSelection,
) -> Result<Vec<u16>> {
    requested_component_indices(metadata, components)
}

fn requested_component_indices(
    metadata: &Metadata,
    components: &ComponentSelection,
) -> Result<Vec<u16>> {
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::ComponentLayout,
            "component selection requires image component metadata",
        )
    })?;
    component_indices_within(image.components, components)
}

/// Validate a request's component selection before any route runs. A
/// whole-image rendered request for a JP2 file whose components differ in
/// precision or signedness, which inspection describes with no single image
/// description, selects nothing to validate; the general presentation
/// resolves its channels from the file's boxes.
fn validate_requested_components(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<()> {
    if options.mode == DecodeMode::Rendered
        && metadata.format == InputFormat::Jp2
        && metadata.image.is_none()
        && options.requested_components == ComponentSelection::All
    {
        return Ok(());
    }
    requested_codestream_component_indices(input, metadata, &options.requested_components).map(drop)
}

/// As [`requested_component_indices`], counting the components of a raw
/// Part 1 or HTJ2K codestream, or of a JP2 file's primary codestream, from
/// SIZ when inspection reports no single image description because its
/// components differ in precision or signedness.
fn requested_codestream_component_indices(
    input: &[u8],
    metadata: &Metadata,
    components: &ComponentSelection,
) -> Result<Vec<u16>> {
    if metadata.image.is_none() {
        let codestream_bytes = match metadata.format {
            InputFormat::J2kCodestream | InputFormat::Htj2kCodestream => Some(input),
            InputFormat::Jp2 => primary_part1_codestream_bytes(input, metadata)?,
            _ => None,
        };
        if let Some(codestream_bytes) = codestream_bytes {
            let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
            return component_indices_within(parsed.siz.component_count(), components);
        }
    }
    requested_component_indices(metadata, components)
}

/// Validate a component selection against `count` codestream components.
fn component_indices_within(count: u16, components: &ComponentSelection) -> Result<Vec<u16>> {
    match components {
        ComponentSelection::All => Ok((0..count).collect()),
        ComponentSelection::Indices(indices) => {
            if indices.is_empty() {
                return Err(J2kError::InvalidParameter {
                    parameter: "components",
                    message: "component subset must contain at least one component index",
                });
            }
            let mut seen = Vec::new();
            for index in indices {
                if *index >= count {
                    return Err(J2kError::InvalidParameter {
                        parameter: "components",
                        message: "component index is outside the decoded component range",
                    });
                }
                if seen.contains(index) {
                    return Err(J2kError::InvalidParameter {
                        parameter: "components",
                        message: "component subset must not contain duplicate indices",
                    });
                }
                seen.push(*index);
            }
            Ok(indices.clone())
        }
    }
}

fn apply_partial_selection(
    decoded: Image,
    region: Region,
    component_indices: &[u16],
    selection: &ComponentSelection,
    target_layout: ComponentLayout,
) -> Result<Image> {
    let source_component_info = decoded.component_info;
    let source_planes = match decoded.data {
        ImageData::Planes(planes) => planes,
        ImageData::Interleaved(samples) => split_interleaved_to_planes(
            &samples,
            decoded.info.width,
            decoded.info.height,
            u8::try_from(decoded.info.components).map_err(|_| {
                unsupported(
                    UnsupportedFeature::ComponentLayout,
                    "decoded component count exceeds the public image model",
                )
            })?,
            decoded.info.sample_format,
        )?,
    };

    let selected_planes =
        crop_selected_planes(&source_planes, &decoded.info, region, component_indices)?;
    let info = ImageInfo::new(
        region.width,
        region.height,
        u16::try_from(component_indices.len()).map_err(|_| {
            unsupported(
                UnsupportedFeature::ComponentLayout,
                "component subset exceeds the public image model",
            )
        })?,
        decoded.info.sample_format,
        component_decode_color_model(
            selection,
            u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
        ),
        target_layout,
    )?;
    let component_info = component_indices
        .iter()
        .map(|component_index| {
            let mut component = source_component_info
                .get(usize::from(*component_index))
                .cloned()
                .ok_or_else(sample_size_overflow)?;
            component.width = region.width;
            component.height = region.height;
            component.x_origin = component
                .x_origin
                .checked_add(region.x / u32::from(component.horizontal_separation))
                .ok_or_else(sample_size_overflow)?;
            component.y_origin = component
                .y_origin
                .checked_add(region.y / u32::from(component.vertical_separation))
                .ok_or_else(sample_size_overflow)?;
            Ok(component)
        })
        .collect::<Result<Vec<_>>>()?;

    match target_layout {
        ComponentLayout::Planar => Ok(Image {
            component_info,
            info,
            data: ImageData::Planes(selected_planes),
        }),
        ComponentLayout::Interleaved => Ok(Image {
            data: ImageData::Interleaved(interleave_planes(
                &selected_planes,
                region.width,
                region.height,
                decoded.info.sample_format,
            )?),
            component_info,
            info,
        }),
    }
}

fn crop_selected_planes(
    source_planes: &[Vec<u8>],
    info: &ImageInfo,
    region: Region,
    component_indices: &[u16],
) -> Result<Vec<Vec<u8>>> {
    let bytes_per_sample = public_bytes_per_sample("sample_format", info.sample_format)?;
    let row_bytes = checked_public_row_bytes("sample_format", info.width, 1, bytes_per_sample)?;
    let output_row_bytes =
        checked_public_row_bytes("sample_format", region.width, 1, bytes_per_sample)?;
    let capacity = output_row_bytes
        .checked_mul(region.height as usize)
        .ok_or_else(sample_size_overflow)?;
    let mut output = Vec::with_capacity(component_indices.len());

    for component in component_indices {
        let plane =
            source_planes
                .get(usize::from(*component))
                .ok_or_else(|| J2kError::InvalidInput {
                    offset: None,
                    message: "decoded plane count was smaller than metadata requires".into(),
                })?;
        let mut cropped = Vec::with_capacity(capacity);
        for y in region.y..region.y + region.height {
            let row_start = (y as usize)
                .checked_mul(row_bytes)
                .and_then(|value| {
                    value.checked_add((region.x as usize).checked_mul(bytes_per_sample)?)
                })
                .ok_or_else(sample_size_overflow)?;
            let row_end = row_start
                .checked_add(output_row_bytes)
                .ok_or_else(sample_size_overflow)?;
            cropped.extend_from_slice(plane.get(row_start..row_end).ok_or_else(|| {
                J2kError::InvalidInput {
                    offset: None,
                    message: "decoded plane was smaller than image metadata requires".into(),
                }
            })?);
        }
        output.push(cropped);
    }

    Ok(output)
}

fn interleave_planes(
    planes: &[Vec<u8>],
    width: u32,
    height: u32,
    sample_format: SampleFormat,
) -> Result<Vec<u8>> {
    let pixels = pixel_count(width, height)?;
    let bytes_per_sample = public_bytes_per_sample("sample_format", sample_format)?;
    let component_count = planes.len();
    let plane_bytes = pixels
        .checked_mul(bytes_per_sample)
        .ok_or_else(sample_size_overflow)?;
    if planes.iter().any(|plane| plane.len() < plane_bytes) {
        return Err(J2kError::InvalidInput {
            offset: None,
            message: "decoded plane was smaller than image metadata requires".into(),
        });
    }
    let capacity = pixels
        .checked_mul(component_count)
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or_else(sample_size_overflow)?;
    let mut output = Vec::new();
    output.try_reserve_exact(capacity).map_err(|_| {
        unsupported(
            UnsupportedFeature::ComponentLayout,
            "interleaved output allocation could not be reserved",
        )
    })?;
    output.resize(capacity, 0_u8);

    if let [red, green, blue] = planes {
        match bytes_per_sample {
            1 => {
                for (((pixel, red), green), blue) in output
                    .as_chunks_mut::<3>()
                    .0
                    .iter_mut()
                    .zip(red.iter())
                    .zip(green.iter())
                    .zip(blue.iter())
                {
                    pixel[0] = *red;
                    pixel[1] = *green;
                    pixel[2] = *blue;
                }
                return Ok(output);
            }
            2 => {
                for (((pixel, red), green), blue) in output
                    .as_chunks_mut::<6>()
                    .0
                    .iter_mut()
                    .zip(red.as_chunks::<2>().0.iter())
                    .zip(green.as_chunks::<2>().0.iter())
                    .zip(blue.as_chunks::<2>().0.iter())
                {
                    pixel[0] = red[0];
                    pixel[1] = red[1];
                    pixel[2] = green[0];
                    pixel[3] = green[1];
                    pixel[4] = blue[0];
                    pixel[5] = blue[1];
                }
                return Ok(output);
            }
            _ => {}
        }
    }

    for pixel in 0..pixels {
        let sample_offset = pixel
            .checked_mul(bytes_per_sample)
            .ok_or_else(sample_size_overflow)?;
        let pixel_output_offset = pixel
            .checked_mul(component_count)
            .and_then(|value| value.checked_mul(bytes_per_sample))
            .ok_or_else(sample_size_overflow)?;
        for (component, plane) in planes.iter().enumerate() {
            let sample = plane
                .get(sample_offset..sample_offset + bytes_per_sample)
                .ok_or_else(|| J2kError::InvalidInput {
                    offset: None,
                    message: "decoded plane was smaller than image metadata requires".into(),
                })?;
            let output_offset = pixel_output_offset
                .checked_add(
                    component
                        .checked_mul(bytes_per_sample)
                        .ok_or_else(sample_size_overflow)?,
                )
                .ok_or_else(sample_size_overflow)?;
            output[output_offset..output_offset + bytes_per_sample].copy_from_slice(sample);
        }
    }

    Ok(output)
}

fn partial_decode_target_info(input: &[u8], options: &PartialDecodeOptions) -> Result<ImageInfo> {
    resolved_partial_decode_target(input, options).map(|(info, _)| info)
}

/// The output description of [`decode_partial`] for `options`, and the
/// general Part 1 plan where the target description comes from it.
fn resolved_partial_decode_target(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<(ImageInfo, Option<Box<GeneralPartialTarget>>)> {
    if input.is_empty() {
        return Err(J2kError::TruncatedInput {
            needed: 1,
            remaining: 0,
        });
    }

    #[cfg(feature = "std")]
    if let Some(info) = htj2k_partial_target_info(input, options)? {
        return Ok((info, None));
    }
    match partial_decode_target(input, options)? {
        PartialTarget::Profile(info) | PartialTarget::CompatibilityCrop(info) => Ok((info, None)),
        PartialTarget::General(general) => Ok((general.plan.info.clone(), Some(general))),
    }
}

/// The output description of the HT partial route of [`decode_partial_routed`]
/// that serves `options`, if one does, or that route's refusal.
#[cfg(feature = "std")]
fn htj2k_partial_target_info(
    input: &[u8],
    options: &PartialDecodeOptions,
) -> Result<Option<ImageInfo>> {
    if let Some((_, info, _)) = ht_roi::prepare(input, options)? {
        return Ok(Some(info));
    }
    if let Some((_, info, _)) = prepare_lossy_ht_spatial_region_target(input, options)? {
        return Ok(Some(info));
    }
    if let Some((_, info, _)) = prepare_htj2k_reduced_component_target(input, options)? {
        return Ok(Some(info));
    }
    if let Some((_, info, _)) = prepare_htj2k_codestream_component_zero_target(input, options)? {
        return Ok(Some(info));
    }
    if options.region.is_some() && is_lossy_ht_u16_greyscale_source(input)? {
        return Err(unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "lossy HT spatial regions require raw planar component zero, no tile or layer limit, and zero through two discarded levels",
        ));
    }
    Ok(None)
}

/// Who serves a Part 1 partial request, as [`decode_partial_routed`] chooses
/// after its HT routes.
enum PartialTarget {
    /// A profile-scoped route other than the compatibility crop, with its
    /// output description.
    Profile(ImageInfo),
    /// The compatibility crop of the profile-scoped routes, which decodes the
    /// whole image and crops it, with its output description.
    CompatibilityCrop(ImageInfo),
    /// The general Part 1 path, after every profile-scoped route refused the
    /// request as unsupported.
    General(Box<GeneralPartialTarget>),
}

/// A general Part 1 partial plan with the metadata its classification read,
/// so that a later decode need not inspect, and admit, again.
struct GeneralPartialTarget {
    plan: GeneralPart1Partial,
    metadata: Metadata,
}

/// Mirror the route choice of [`decode_partial_routed`] after its HT routes.
fn partial_decode_target(input: &[u8], options: &PartialDecodeOptions) -> Result<PartialTarget> {
    let (metadata, general) = inspect_with_general_part1(input, &InspectOptions::default())?;
    match profile_scoped_target(input, &metadata, options, &general) {
        Ok((info, false)) => Ok(PartialTarget::Profile(info)),
        Ok((info, true)) => Ok(PartialTarget::CompatibilityCrop(info)),
        Err(refusal) if general_part1_partial_fallback(&refusal) => {
            plan_general_part1_partial(input, &metadata, options, general)?
                .map(|plan| {
                    PartialTarget::General(Box::new(GeneralPartialTarget { plan, metadata }))
                })
                .ok_or(refusal)
        }
        Err(error) => Err(error),
    }
}

/// The output description of [`decode_partial_profile_scoped`].
#[cfg(test)]
fn profile_scoped_target_info(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<ImageInfo> {
    profile_scoped_target(input, metadata, options, general).map(|(info, _)| info)
}

/// The output description of [`decode_partial_profile_scoped`], and whether
/// its compatibility crop serves the request.
fn profile_scoped_target(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
    general: &GeneralPart1Inspection,
) -> Result<(ImageInfo, bool)> {
    validate_partial_quality_layer_profile(input, metadata, options)?;
    // Mirrors decode_partial: only the routes that reconstruct component zero
    // alone or return components before the inverse component transformation
    // serve a codestream-domain request that the transformation reaches.
    if codestream_domain_reaches_component_transform(input, metadata, options)? {
        if let Some(info) = p0_08_heterogeneous_reversible_target_info(input, metadata, options)? {
            return Ok((info, false));
        }
        if let Some(info) = p0_07_progression_change_target_info(input, metadata, options)? {
            return Ok((info, false));
        }
        if let Some(info) = selective_part1_discard_target_info(input, metadata, options)? {
            return Ok((info, false));
        }
        return Err(codestream_domain_refusal());
    }
    if let Some(info) = p0_08_heterogeneous_reversible_target_info(input, metadata, options)? {
        return Ok((info, false));
    }
    if let Some(info) = p0_07_progression_change_target_info(input, metadata, options)? {
        return Ok((info, false));
    }
    // The bounded native multi-tile profile: the discard route below admits
    // its requests but decodes them through the prepared native route, whose
    // option checks decide the outcome.
    if let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? {
        let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
        if is_native_multitile_partial_profile(metadata, codestream_bytes, &parsed) {
            let (region, component_indices) = validate_native_multitile_partial_options(
                metadata,
                codestream_bytes,
                &parsed,
                options,
            )?;
            return ImageInfo::new(
                region.width,
                region.height,
                u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
                SampleFormat::U8,
                ColorModel::Grayscale,
                ComponentLayout::Planar,
            )
            .map(|info| (info, false));
        }
    }
    if let Some(info) = selective_part1_discard_target_info(input, metadata, options)? {
        return Ok((info, false));
    }
    // The order of decode_partial_profile_scoped: the named routes first,
    // then the direct selective profiles, whose multi-tile spatial requests
    // only the bounded native profile serves, then the multi-tile region
    // route and the compatibility crop. Other multi-tile spatial requests
    // reach the crop, which serves them or refuses them to the general path
    // exactly as decode_partial does.
    let mut selective_direct = false;
    if let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? {
        let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
        let admission = selective_part1_partial_admission(metadata, codestream_bytes, options)?;
        selective_direct = matches!(admission, SelectivePartialAdmission::Direct { .. });
        if admission
            == (SelectivePartialAdmission::Direct {
                native_subsampled: true,
            })
        {
            let region = direct_part1_region(&parsed, options)?;
            let component_indices = direct_part1_component_indices(&parsed, &options.components)?;
            let discard_levels = direct_part1_discard_levels(&parsed, options)?;
            let descriptors = part1_component_info_at_resolution(
                codestream_bytes,
                &ComponentSelection::Indices(component_indices.clone()),
                Some(region),
                discard_levels,
            )?;
            let sample_format = descriptors
                .first()
                .map(|component| component.sample_format)
                .ok_or_else(sample_size_overflow)?;
            let output_region = reduced_part1_region(&parsed.siz, region, discard_levels)?;
            return ImageInfo::new(
                output_region.width,
                output_region.height,
                u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
                sample_format,
                component_decode_color_model(
                    &options.components,
                    u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
                ),
                ComponentLayout::Planar,
            )
            .map(|info| (info, false));
        }
    }
    if !selective_direct && options.max_quality_layers.is_some() {
        return Err(quality_layer_route_refusal());
    }
    if let Some(info) = multitile_partial_region_target_info(input, metadata, options)? {
        return Ok((info, false));
    }
    if !selective_direct {
        refuse_unrouted_native_subsampled_partial(input, metadata)?;
    }
    let selective_component_profile = selective_direct
        || (options.tile.is_none()
            && options.resolution == ResolutionLevel::Full
            && primary_part1_codestream_bytes(input, metadata)?
                .is_some_and(is_direct_selective_part1_component_profile));
    if selective_component_profile {
        validate_partial_options_without_support(metadata, options)?;
    } else {
        validate_partial_options(input, metadata, options)?;
    }
    // The direct selective route decodes its requests itself; only the
    // compatibility crop decodes the whole image first.
    if !selective_direct {
        refuse_general_only_jp2_crop(input, metadata, options, general)?;
    }
    let region = partial_output_region(metadata, options)?;
    let component_indices = partial_component_indices(metadata, &options.components)?;
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial decode requires image dimensions from metadata inspection",
        )
    })?;
    ImageInfo::new(
        region.width,
        region.height,
        u16::try_from(component_indices.len()).map_err(|_| {
            unsupported(
                UnsupportedFeature::ComponentLayout,
                "component subset exceeds the public image model",
            )
        })?,
        image.sample_format,
        component_decode_color_model(
            &options.components,
            u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
        ),
        options.target_layout,
    )
    .map(|info| (info, !selective_direct))
}

fn p0_08_heterogeneous_reversible_target_info(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<ImageInfo>> {
    if !is_p0_08_output_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_08_heterogeneous_reversible_component_profile(
        codestream_bytes,
        &parsed,
        5,
    ) {
        return Ok(None);
    }
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "Profile-0 P0.08 decode requires image sample metadata",
        )
    })?;
    ImageInfo::new(
        17,
        96,
        1,
        image.sample_format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )
    .map(Some)
}

fn p0_07_progression_change_target_info(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<ImageInfo>> {
    if !is_p0_07_output_request(options) {
        return Ok(None);
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if !codestream::is_supported_part1_p0_07_progression_change_component_profile(
        codestream_bytes,
        &parsed,
    ) {
        return Ok(None);
    }
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "Profile-0 P0.07 decode requires image sample metadata",
        )
    })?;
    ImageInfo::new(
        128,
        128,
        1,
        image.sample_format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )
    .map(Some)
}

fn selective_part1_discard_target_info(
    input: &[u8],
    metadata: &Metadata,
    options: &PartialDecodeOptions,
) -> Result<Option<ImageInfo>> {
    let ResolutionLevel::Reduced { discard_levels } = options.resolution else {
        return Ok(None);
    };
    if discard_levels == 0 {
        return Ok(None);
    }
    if options.tile.is_some() || options.target_layout != ComponentLayout::Planar {
        return Ok(None);
    }
    if options.max_quality_layers == Some(0) {
        return Err(J2kError::InvalidParameter {
            parameter: "max_quality_layers",
            message: "maximum quality layers must be at least one",
        });
    }
    let Some(codestream_bytes) = primary_part1_codestream_bytes(input, metadata)? else {
        return Ok(None);
    };
    let parsed = codestream::parse(codestream_bytes).map_err(map_codestream_error)?;
    if codestream::is_supported_part1_native_subsampled_component_profile(&parsed) {
        // Native subsampled reductions retain per-component output geometry
        // and are handled by the direct planar route rather than this uniform
        // reduced-image compatibility path.
        return Ok(None);
    }
    let reduced_mct_component_zero = matches!(
        &options.components,
        ComponentSelection::Indices(indices) if indices.as_slice() == [0_u16]
    );
    let reduced_heterogeneous_profile = options.region.is_none()
        && options.max_quality_layers.is_none()
        && reduced_mct_component_zero
        && codestream::is_supported_part1_reduced_heterogeneous_irreversible_component_profile(
            codestream_bytes,
            &parsed,
            discard_levels,
        );
    let reduced_roi_profile = options.region.is_none()
        && options.max_quality_layers.is_none()
        && reduced_mct_component_zero
        && codestream::is_supported_part1_reduced_roi_irreversible_component_profile(
            codestream_bytes,
            &parsed,
            discard_levels,
        );
    let Some(coding_style) = parsed.uniform_effective_coding_style().or_else(|| {
        (reduced_heterogeneous_profile || reduced_roi_profile)
            .then(|| parsed.effective_coding_style(0))
            .flatten()
    }) else {
        return Ok(None);
    };
    let reduced_mct_profile = options.region.is_none()
        && options.max_quality_layers.is_none()
        && reduced_mct_component_zero
        && coding_style.multiple_component_transform
        && (codestream::is_supported_part1_reduced_reversible_mct_component_profile(
            codestream_bytes,
            &parsed,
            discard_levels,
        ) || codestream::is_supported_part1_reduced_irreversible_mct_component_profile(
            codestream_bytes,
            &parsed,
            discard_levels,
        ));
    let reduced_profile =
        reduced_mct_profile || reduced_heterogeneous_profile || reduced_roi_profile;
    if (!is_direct_selective_part1_component_profile(codestream_bytes) && !reduced_profile)
        || (coding_style.multiple_component_transform && !reduced_mct_profile)
        || discard_levels > coding_style.decomposition_levels
    {
        return Ok(None);
    }
    let scale = 1_u32
        .checked_shl(u32::from(discard_levels))
        .ok_or_else(sample_size_overflow)?;
    let image = metadata.image.as_ref().ok_or_else(|| {
        unsupported(
            UnsupportedFeature::PartialDecodeMode,
            "partial discard decode requires image dimensions",
        )
    })?;
    let full_region = options.region.unwrap_or(Region {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    });
    let tile_plan = codestream::plan_tile_region_decode(
        &parsed,
        codestream::TileRegionRequest {
            x: full_region.x,
            y: full_region.y,
            width: full_region.width,
            height: full_region.height,
        },
    )
    .map_err(map_codestream_error)?;
    if tile_plan
        .tiles
        .iter()
        .any(|planned| planned.tile.x % scale != 0 || planned.tile.y % scale != 0)
    {
        return Ok(None);
    }
    let component_indices = partial_component_indices(metadata, &options.components)?;
    let reduced_region = reduced_part1_region(&parsed.siz, full_region, discard_levels)?;
    ImageInfo::new(
        reduced_region.width,
        reduced_region.height,
        u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
        image.sample_format,
        component_decode_color_model(
            &options.components,
            u16::try_from(component_indices.len()).map_err(|_| sample_size_overflow())?,
        ),
        options.target_layout,
    )
    .map(Some)
}
fn ceil_div_u32(value: u32, divisor: u32) -> Result<u32> {
    if divisor == 0 {
        return Err(J2kError::InvalidInput {
            offset: None,
            message: "division by zero while deriving tile grid".into(),
        });
    }
    Ok(value.div_ceil(divisor))
}

fn split_interleaved_to_planes(
    samples: &[u8],
    width: u32,
    height: u32,
    components: u8,
    sample_format: SampleFormat,
) -> Result<Vec<Vec<u8>>> {
    let pixels = pixel_count(width, height)?;
    let bytes_per_sample = public_bytes_per_sample("sample_format", sample_format)?;
    let component_count = usize::from(components);
    let required = pixels
        .checked_mul(component_count)
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or_else(sample_size_overflow)?;
    if samples.len() < required {
        return Err(J2kError::InvalidInput {
            offset: None,
            message: "decoded sample buffer was smaller than image metadata requires".into(),
        });
    }

    let mut planes = (0..component_count)
        .map(|_| Vec::with_capacity(pixels * bytes_per_sample))
        .collect::<Vec<_>>();
    let pixel_bytes = component_count
        .checked_mul(bytes_per_sample)
        .ok_or_else(sample_size_overflow)?;
    for pixel in samples[..required].chunks_exact(pixel_bytes) {
        for (component, plane) in planes.iter_mut().enumerate() {
            let start = component
                .checked_mul(bytes_per_sample)
                .ok_or_else(sample_size_overflow)?;
            plane.extend_from_slice(&pixel[start..start + bytes_per_sample]);
        }
    }

    Ok(planes)
}

fn copy_image_into_target(image: &Image, target: &mut ImageViewMut<'_>) -> Result<()> {
    match (&image.data, target) {
        (
            ImageData::Planes(source_planes),
            ImageViewMut::Planar {
                info,
                planes: target_planes,
            },
        ) => {
            validate_decode_target_info(&image.info, info)?;
            if source_planes.len() != target_planes.len() {
                return Err(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "target plane count must match decoded component count",
                });
            }

            let row_bytes = checked_public_row_bytes(
                "target.info",
                image.info.width,
                1,
                public_bytes_per_sample("target.info", image.info.sample_format)?,
            )?;
            for (source, target) in source_planes.iter().zip(target_planes.iter()) {
                if target.width != image.info.width || target.height != image.info.height {
                    return Err(J2kError::InvalidParameter {
                        parameter: "plane",
                        message: "target plane dimensions must match decoded image dimensions",
                    });
                }
                if target.sample_format != image.info.sample_format {
                    return Err(J2kError::InvalidParameter {
                        parameter: "plane.sample_format",
                        message: "target plane sample format must match decoded image sample format",
                    });
                }
                validate_copy_rows(
                    source,
                    row_bytes,
                    target.samples.len(),
                    target.stride_bytes,
                    image.info.height,
                )?;
            }
            for (source, target) in source_planes.iter().zip(target_planes.iter_mut()) {
                copy_rows(
                    source,
                    row_bytes,
                    target.samples,
                    target.stride_bytes,
                    image.info.height,
                )?;
            }

            Ok(())
        }
        (
            ImageData::Interleaved(source),
            ImageViewMut::Interleaved {
                info,
                samples,
                stride_bytes,
            },
        ) => {
            validate_decode_target_info(&image.info, info)?;
            let row_bytes = checked_public_row_bytes(
                "target.info",
                image.info.width,
                image.info.components,
                public_bytes_per_sample("target.info", image.info.sample_format)?,
            )?;
            copy_rows(source, row_bytes, samples, *stride_bytes, image.info.height)
        }
        _ => Err(J2kError::InvalidParameter {
            parameter: "target",
            message: "target layout must match decode layout",
        }),
    }
}

fn copy_native_component_image_into_target(
    image: &Image,
    target: &mut ImageViewMut<'_>,
) -> Result<()> {
    if matches!(image.data, ImageData::Planes(_)) {
        validate_decode_target_components(&image.info, &image.component_info, target)?;
    }
    match (&image.data, target) {
        (
            ImageData::Planes(source_planes),
            ImageViewMut::Planar {
                info: _,
                planes: target_planes,
            },
        ) => {
            if source_planes.len() != image.component_info.len() {
                return Err(sample_size_overflow());
            }
            for ((source, target), component) in source_planes
                .iter()
                .zip(target_planes.iter())
                .zip(&image.component_info)
            {
                let row_bytes = checked_public_row_bytes(
                    "plane.sample_format",
                    component.width,
                    1,
                    public_bytes_per_sample("plane.sample_format", component.sample_format)?,
                )?;
                validate_copy_rows(
                    source,
                    row_bytes,
                    target.samples.len(),
                    target.stride_bytes,
                    component.height,
                )?;
            }
            for ((source, target), component) in source_planes
                .iter()
                .zip(target_planes.iter_mut())
                .zip(&image.component_info)
            {
                let row_bytes = checked_public_row_bytes(
                    "plane.sample_format",
                    component.width,
                    1,
                    public_bytes_per_sample("plane.sample_format", component.sample_format)?,
                )?;
                copy_rows(
                    source,
                    row_bytes,
                    target.samples,
                    target.stride_bytes,
                    component.height,
                )?;
            }

            Ok(())
        }
        (
            ImageData::Interleaved(source),
            ImageViewMut::Interleaved {
                info,
                samples,
                stride_bytes,
            },
        ) => {
            validate_decode_target_info(&image.info, info)?;
            let row_bytes = checked_public_row_bytes(
                "target.info",
                image.info.width,
                image.info.components,
                public_bytes_per_sample("target.info", image.info.sample_format)?,
            )?;
            copy_rows(source, row_bytes, samples, *stride_bytes, image.info.height)
        }
        _ => Err(J2kError::InvalidParameter {
            parameter: "target",
            message: "target layout must match decode layout",
        }),
    }
}

fn validate_decode_target_info(decoded: &ImageInfo, target: &ImageInfo) -> Result<()> {
    if target.width != decoded.width
        || target.height != decoded.height
        || target.components != decoded.components
        || target.sample_format != decoded.sample_format
        || target.color_model != decoded.color_model
        || target.layout != decoded.layout
    {
        return Err(J2kError::InvalidParameter {
            parameter: "target.info",
            message: "target image info must match decoded image info",
        });
    }

    Ok(())
}

fn validate_decode_target(expected: &ImageInfo, target: &ImageViewMut<'_>) -> Result<()> {
    match target {
        ImageViewMut::Planar {
            info,
            planes: target_planes,
        } => {
            validate_decode_target_info(expected, info)?;
            if target_planes.len() != usize::from(expected.components) {
                return Err(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "target plane count must match decoded component count",
                });
            }
            for plane in target_planes.iter() {
                if plane.width != expected.width || plane.height != expected.height {
                    return Err(J2kError::InvalidParameter {
                        parameter: "plane",
                        message: "target plane dimensions must match decoded image dimensions",
                    });
                }
                if plane.sample_format != expected.sample_format {
                    return Err(J2kError::InvalidParameter {
                        parameter: "plane.sample_format",
                        message: "target plane sample format must match decoded image sample format",
                    });
                }
                let row_bytes = checked_public_row_bytes(
                    "target.info",
                    expected.width,
                    1,
                    public_bytes_per_sample("target.info", expected.sample_format)?,
                )?;
                if plane.stride_bytes < row_bytes {
                    return Err(J2kError::InvalidParameter {
                        parameter: "stride_bytes",
                        message: "target stride must be at least one decoded row",
                    });
                }
                let required = plane
                    .stride_bytes
                    .checked_mul(expected.height as usize)
                    .ok_or_else(sample_size_overflow)?;
                if plane.samples.len() < required {
                    return Err(J2kError::BufferTooSmall {
                        required,
                        provided: plane.samples.len(),
                    });
                }
            }
            Ok(())
        }
        ImageViewMut::Interleaved {
            info,
            samples,
            stride_bytes,
        } => {
            validate_decode_target_info(expected, info)?;
            let row_bytes = checked_public_row_bytes(
                "target.info",
                expected.width,
                expected.components,
                public_bytes_per_sample("target.info", expected.sample_format)?,
            )?;
            if *stride_bytes < row_bytes {
                return Err(J2kError::InvalidParameter {
                    parameter: "stride_bytes",
                    message: "target stride must be at least one decoded row",
                });
            }
            let required = stride_bytes
                .checked_mul(expected.height as usize)
                .ok_or_else(sample_size_overflow)?;
            if samples.len() < required {
                return Err(J2kError::BufferTooSmall {
                    required,
                    provided: samples.len(),
                });
            }
            Ok(())
        }
    }
}

fn validate_decode_target_components(
    expected: &ImageInfo,
    components: &[ComponentInfo],
    target: &ImageViewMut<'_>,
) -> Result<()> {
    let ImageViewMut::Planar {
        info,
        planes: target_planes,
    } = target
    else {
        return Err(unsupported(
            UnsupportedFeature::ComponentLayout,
            "native component descriptors require planar caller output",
        ));
    };
    validate_decode_target_info(expected, info)?;
    if target_planes.len() != components.len() {
        return Err(J2kError::InvalidParameter {
            parameter: "planes",
            message: "target plane count must match selected component descriptors",
        });
    }
    for (plane, component) in target_planes.iter().zip(components) {
        if plane.width != component.width || plane.height != component.height {
            return Err(J2kError::InvalidParameter {
                parameter: "plane",
                message: "target plane dimensions must match its native component descriptor",
            });
        }
        if plane.sample_format != component.sample_format {
            return Err(J2kError::InvalidParameter {
                parameter: "plane.sample_format",
                message: "target plane sample format must match its component descriptor",
            });
        }
        let row_bytes = checked_public_row_bytes(
            "plane.sample_format",
            component.width,
            1,
            public_bytes_per_sample("plane.sample_format", component.sample_format)?,
        )?;
        if plane.stride_bytes < row_bytes {
            return Err(J2kError::InvalidParameter {
                parameter: "stride_bytes",
                message: "target stride must hold one native component row",
            });
        }
        let rows = usize::try_from(component.height).map_err(|_| sample_size_overflow())?;
        let required = if rows == 0 {
            0
        } else {
            (rows - 1)
                .checked_mul(plane.stride_bytes)
                .and_then(|offset| offset.checked_add(row_bytes))
                .ok_or_else(sample_size_overflow)?
        };
        if plane.samples.len() < required {
            return Err(J2kError::BufferTooSmall {
                required,
                provided: plane.samples.len(),
            });
        }
    }
    Ok(())
}

fn copy_rows(
    source: &[u8],
    row_bytes: usize,
    target: &mut [u8],
    target_stride: usize,
    height: u32,
) -> Result<()> {
    validate_copy_rows(source, row_bytes, target.len(), target_stride, height)?;

    for row in 0..height as usize {
        let source_start = row * row_bytes;
        let target_start = row * target_stride;
        target[target_start..target_start + row_bytes]
            .copy_from_slice(&source[source_start..source_start + row_bytes]);
    }

    Ok(())
}

fn validate_copy_rows(
    source: &[u8],
    row_bytes: usize,
    target_len: usize,
    target_stride: usize,
    height: u32,
) -> Result<()> {
    if target_stride < row_bytes {
        return Err(J2kError::InvalidParameter {
            parameter: "stride_bytes",
            message: "target stride must be at least one decoded row",
        });
    }

    let source_required = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(sample_size_overflow)?;
    if source.len() < source_required {
        return Err(J2kError::InvalidInput {
            offset: None,
            message: "decoded sample buffer was smaller than image metadata requires".into(),
        });
    }

    let target_required = target_stride
        .checked_mul(height as usize)
        .ok_or_else(sample_size_overflow)?;
    if target_len < target_required {
        return Err(J2kError::BufferTooSmall {
            required: target_required,
            provided: target_len,
        });
    }

    Ok(())
}

fn pixel_count(width: u32, height: u32) -> Result<usize> {
    width
        .checked_mul(height)
        .map(|value| value as usize)
        .ok_or_else(sample_size_overflow)
}

fn sample_size_overflow() -> J2kError {
    J2kError::InvalidInput {
        offset: None,
        message: "decoded sample size overflowed usize".into(),
    }
}

fn validate_plane(
    parameter: &'static str,
    len: usize,
    width: u32,
    height: u32,
    stride_bytes: usize,
    sample_format: SampleFormat,
) -> Result<()> {
    if width == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "width",
            message: "plane width must be greater than zero",
        });
    }
    if height == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "height",
            message: "plane height must be greater than zero",
        });
    }

    let row_bytes = checked_public_row_bytes(
        parameter,
        width,
        1,
        public_bytes_per_sample(parameter, sample_format)?,
    )?;
    if stride_bytes < row_bytes {
        return Err(J2kError::InvalidParameter {
            parameter,
            message: "plane stride must be at least one packed row",
        });
    }

    let required = stride_bytes
        .checked_mul(height as usize)
        .ok_or(J2kError::InvalidParameter {
            parameter,
            message: "plane byte size overflowed usize",
        })?;
    if len < required {
        return Err(J2kError::BufferTooSmall {
            required,
            provided: len,
        });
    }

    Ok(())
}

fn validate_image_view(image: &ImageView<'_>) -> Result<()> {
    match image {
        ImageView::Planar { info, planes } => {
            if info.layout != ComponentLayout::Planar {
                return Err(J2kError::InvalidParameter {
                    parameter: "info.layout",
                    message: "planar image view requires planar image info",
                });
            }
            if planes.len() != usize::from(info.components) {
                return Err(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "plane count must match image component count",
                });
            }
        }
        ImageView::Interleaved {
            info,
            samples,
            stride_bytes,
        } => {
            if info.layout != ComponentLayout::Interleaved {
                return Err(J2kError::InvalidParameter {
                    parameter: "info.layout",
                    message: "interleaved image view requires interleaved image info",
                });
            }
            validate_interleaved_view(
                "samples",
                samples.len(),
                info.width,
                info.height,
                info.components,
                *stride_bytes,
                info.sample_format,
            )?;
        }
    }

    Ok(())
}

fn validate_image_view_mut(image: &ImageViewMut<'_>) -> Result<()> {
    match image {
        ImageViewMut::Planar { info, planes } => {
            if info.layout != ComponentLayout::Planar {
                return Err(J2kError::InvalidParameter {
                    parameter: "info.layout",
                    message: "planar image view requires planar image info",
                });
            }
            if planes.len() != usize::from(info.components) {
                return Err(J2kError::InvalidParameter {
                    parameter: "planes",
                    message: "plane count must match image component count",
                });
            }
            for plane in planes.iter() {
                validate_plane(
                    "plane",
                    plane.samples.len(),
                    plane.width,
                    plane.height,
                    plane.stride_bytes,
                    plane.sample_format,
                )?;
            }
        }
        ImageViewMut::Interleaved {
            info,
            samples,
            stride_bytes,
        } => {
            if info.layout != ComponentLayout::Interleaved {
                return Err(J2kError::InvalidParameter {
                    parameter: "info.layout",
                    message: "interleaved image view requires interleaved image info",
                });
            }
            validate_interleaved_view(
                "samples",
                samples.len(),
                info.width,
                info.height,
                info.components,
                *stride_bytes,
                info.sample_format,
            )?;
        }
    }

    Ok(())
}

fn validate_interleaved_view(
    parameter: &'static str,
    len: usize,
    width: u32,
    height: u32,
    components: u16,
    stride_bytes: usize,
    sample_format: SampleFormat,
) -> Result<()> {
    if width == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "width",
            message: "image width must be greater than zero",
        });
    }
    if height == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "height",
            message: "image height must be greater than zero",
        });
    }
    if components == 0 {
        return Err(J2kError::InvalidParameter {
            parameter: "components",
            message: "image must contain at least one component",
        });
    }

    let row_bytes = checked_public_row_bytes(
        parameter,
        width,
        components,
        public_bytes_per_sample(parameter, sample_format)?,
    )?;
    if stride_bytes < row_bytes {
        return Err(J2kError::InvalidParameter {
            parameter,
            message: "interleaved stride must be at least one packed row",
        });
    }

    let required = stride_bytes
        .checked_mul(height as usize)
        .ok_or(J2kError::InvalidParameter {
            parameter,
            message: "image byte size overflowed usize",
        })?;
    if len < required {
        return Err(J2kError::BufferTooSmall {
            required,
            provided: len,
        });
    }

    Ok(())
}

fn public_bytes_per_sample(parameter: &'static str, sample_format: SampleFormat) -> Result<usize> {
    if sample_format.bits_per_sample == 0 {
        return Err(J2kError::InvalidParameter {
            parameter,
            message: "sample precision must be greater than zero",
        });
    }
    if sample_format.bits_per_sample <= 8 && sample_format.byte_order.is_some() {
        return Err(J2kError::InvalidParameter {
            parameter,
            message: "one-byte sample formats must not declare byte order",
        });
    }
    if sample_format.bits_per_sample > 8 && sample_format.byte_order.is_none() {
        return Err(J2kError::InvalidParameter {
            parameter,
            message: "multi-byte sample formats require explicit byte order",
        });
    }

    Ok(usize::from(sample_format.bits_per_sample).saturating_add(7) / 8)
}

fn checked_public_row_bytes(
    parameter: &'static str,
    width: u32,
    components: u16,
    bytes_per_sample: usize,
) -> Result<usize> {
    (width as usize)
        .checked_mul(usize::from(components))
        .and_then(|value| value.checked_mul(bytes_per_sample))
        .ok_or(J2kError::InvalidParameter {
            parameter,
            message: "packed row byte size overflowed usize",
        })
}

#[cfg(test)]
mod effective_coding_style_tests {
    use super::*;

    fn subsampled_fixture(width: u32, height: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
        let sampling = [(1_u8, 1_u8), (2, 1), (2, 2)];
        let planes = sampling
            .iter()
            .enumerate()
            .map(|(component, (horizontal, vertical))| {
                let native_width = width.div_ceil(u32::from(*horizontal));
                let native_height = height.div_ceil(u32::from(*vertical));
                (0..native_width * native_height)
                    .map(|sample| {
                        u8::try_from(
                            (sample * (17 + component as u32 * 6)
                                + sample / native_width * 11
                                + component as u32 * 41)
                                % 251,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let components = planes
            .iter()
            .zip(sampling)
            .map(|(samples, (horizontal_separation, vertical_separation))| {
                codestream::SubsampledU8TestComponent {
                    horizontal_separation,
                    vertical_separation,
                    samples,
                }
            })
            .collect::<Vec<_>>();
        let codestream = codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            width,
            height,
            &components,
        )
        .unwrap();
        (codestream, planes)
    }

    fn reduced_subsampled_fixture(width: u32, height: u32) -> Vec<u8> {
        let sampling = [(1_u8, 1_u8), (2, 1), (2, 2)];
        let planes = sampling
            .iter()
            .enumerate()
            .map(|(component, (horizontal, vertical))| {
                let native_width = width.div_ceil(u32::from(*horizontal));
                let native_height = height.div_ceil(u32::from(*vertical));
                (0..native_width * native_height)
                    .map(|sample| {
                        u8::try_from(
                            (sample * (13 + component as u32 * 10)
                                + sample / native_width * 7
                                + component as u32 * 53)
                                % 251,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let components = planes
            .iter()
            .zip(sampling)
            .map(|(samples, (horizontal_separation, vertical_separation))| {
                codestream::SubsampledU8TestComponent {
                    horizontal_separation,
                    vertical_separation,
                    samples,
                }
            })
            .collect::<Vec<_>>();
        codestream::encode_planar_u8_subsampled_one_decomp_test_fixture(width, height, &components)
            .unwrap()
    }

    fn two_level_reduced_subsampled_fixture(width: u32, height: u32) -> Vec<u8> {
        let sampling = [(1_u8, 1_u8), (2, 1), (2, 2)];
        let planes = sampling
            .iter()
            .enumerate()
            .map(|(component, (horizontal, vertical))| {
                let native_width = width.div_ceil(u32::from(*horizontal));
                let native_height = height.div_ceil(u32::from(*vertical));
                (0..native_width * native_height)
                    .map(|sample| {
                        u8::try_from(
                            (sample * (19 + component as u32 * 12)
                                + sample / native_width * 9
                                + component as u32 * 47)
                                % 251,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let components = planes
            .iter()
            .zip(sampling)
            .map(|(samples, (horizontal_separation, vertical_separation))| {
                codestream::SubsampledU8TestComponent {
                    horizontal_separation,
                    vertical_separation,
                    samples,
                }
            })
            .collect::<Vec<_>>();
        codestream::encode_planar_u8_subsampled_two_decomp_test_fixture(width, height, &components)
            .unwrap()
    }

    fn planar_bytes(image: &Image) -> &[Vec<u8>] {
        let ImageData::Planes(planes) = &image.data else {
            panic!("native component decode returned interleaved samples");
        };
        planes
    }

    fn native_multitile_fixture() -> (Vec<u8>, Vec<u8>) {
        let width = 131_u32;
        let height = 99_u32;
        let samples = (0..width * height)
            .map(|sample| u8::try_from((sample * 37 + sample / width * 19 + 11) % 251).unwrap())
            .collect::<Vec<_>>();
        let fixture = codestream::encode_grayscale_u8_two_decomp_multitile(
            codestream::GrayscaleU8Encode {
                width,
                height,
                samples: &samples,
                stride_bytes: usize::try_from(width).unwrap(),
            },
            codestream::TileSize {
                width: 64,
                height: 48,
            },
        )
        .unwrap();
        (fixture, samples)
    }

    fn native_origin_multitile_fixture() -> (Vec<u8>, Vec<u8>) {
        let width = 131_u32;
        let height = 99_u32;
        let samples = (0..width * height)
            .map(|sample| u8::try_from((sample * 43 + sample / width * 23 + 17) % 251).unwrap())
            .collect::<Vec<_>>();
        let fixture = codestream::encode_grayscale_u8_two_decomp_multitile_test_fixture(
            codestream::GrayscaleU8Encode {
                width,
                height,
                samples: &samples,
                stride_bytes: usize::try_from(width).unwrap(),
            },
            codestream::NativeMultitileTestGeometry {
                image_origin_x: 8,
                image_origin_y: 12,
                tile_origin_x: 4,
                tile_origin_y: 4,
                tile_width: 64,
                tile_height: 48,
            },
        )
        .unwrap();
        (fixture, samples)
    }

    fn native_quality_layer_fixture() -> (codestream::NativeQualityLayerTestFixture, Vec<u8>) {
        let width = 32_u32;
        let height = 32_u32;
        let samples = (0..width * height)
            .map(|index| {
                let x = index % width;
                let y = index / width;
                ((x * 29 + y * 47 + x * y * 7 + (x ^ y) * 11) & 0xff) as u8
            })
            .collect::<Vec<_>>();
        let fixture = codestream::encode_grayscale_u8_two_decomp_quality_layer_test_fixture(
            codestream::GrayscaleU8Encode {
                width,
                height,
                samples: &samples,
                stride_bytes: width as usize,
            },
        )
        .unwrap();
        (fixture, samples)
    }

    fn component_decode_options(max_quality_layers: Option<u16>) -> DecodeOptions {
        DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::All,
            max_quality_layers,
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        }
    }

    fn wrap_grayscale_jp2(codestream: &[u8], width: u32, height: u32) -> Vec<u8> {
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut output = Vec::new();
        write_jp2_encode_output(
            &info,
            codestream,
            &EncodeOptions {
                format: OutputFormat::Jp2,
                decomposition_levels: 2,
                ..EncodeOptions::default()
            },
            &mut output,
        )
        .unwrap();
        output
    }

    fn wrap_rgb_jp2(codestream: &[u8], width: u32, height: u32) -> Vec<u8> {
        let info = ImageInfo::new(
            width,
            height,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut output = Vec::new();
        write_jp2_encode_output(
            &info,
            codestream,
            &EncodeOptions {
                format: OutputFormat::Jp2,
                decomposition_levels: 0,
                ..EncodeOptions::default()
            },
            &mut output,
        )
        .unwrap();
        output
    }

    fn jp2_wrapped_native_multitile_fixture(codestream: &[u8]) -> Vec<u8> {
        let info = ImageInfo::new(
            131,
            99,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut output = Vec::new();
        write_jp2_encode_output(
            &info,
            codestream,
            &EncodeOptions {
                format: OutputFormat::Jp2,
                decomposition_levels: 2,
                tile_size: Some(TileSize {
                    width: 64,
                    height: 48,
                }),
                ..EncodeOptions::default()
            },
            &mut output,
        )
        .unwrap();
        output
    }

    fn crop_u8(samples: &[u8], image_width: u32, region: Region) -> Vec<u8> {
        let image_width = usize::try_from(image_width).unwrap();
        let x = usize::try_from(region.x).unwrap();
        let y = usize::try_from(region.y).unwrap();
        let width = usize::try_from(region.width).unwrap();
        (0..usize::try_from(region.height).unwrap())
            .flat_map(|row| {
                let start = (y + row) * image_width + x;
                samples[start..start + width].iter().copied()
            })
            .collect()
    }

    fn execute_prepared_u8(
        prepared: &PreparedPart1Decode<'_>,
        route: Option<codestream::SynthesisCrossoverRoute>,
    ) -> (Vec<u8>, codestream::DecodeStageTimings) {
        let component = &prepared.component_info()[0];
        let stride = usize::try_from(component.width).unwrap();
        let mut samples = vec![0xa5; stride * usize::try_from(component.height).unwrap()];
        let timings = {
            let plane = PlaneMut::new(
                &mut samples,
                component.width,
                component.height,
                stride,
                component.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: prepared.info(),
                planes: &mut planes,
            };
            execute_prepared_part1_decode_into_with_workspace(
                prepared,
                &mut target,
                &mut Part1DecodeWorkspace::new(),
                codestream::PreparedPart1ExecutionOptions {
                    instrumentation: codestream::DecodeInstrumentation::DetailedProfile,
                    collect_tier1_work_counters: true,
                    parallelism: codestream::DecodeExecutionParallelism::Serial,
                    synthesis_crossover_route: route,
                    ..codestream::PreparedPart1ExecutionOptions::default()
                },
            )
            .unwrap()
        };
        (samples, timings)
    }

    #[test]
    fn genuine_quality_layers_are_exact_across_owned_caller_info_and_prepared_routes() {
        let (fixture, samples) = native_quality_layer_fixture();
        let full_options = component_decode_options(None);
        let limited_options = component_decode_options(Some(1));
        let oracle = decode(&fixture.one_layer_oracle, &full_options).unwrap();
        let full = decode(&fixture.two_layer_codestream, &full_options).unwrap();
        let limited = decode(&fixture.two_layer_codestream, &limited_options).unwrap();
        assert_eq!(planar_bytes(&limited), planar_bytes(&oracle));
        assert_ne!(planar_bytes(&limited), planar_bytes(&full));
        assert_eq!(planar_bytes(&full)[0], samples);
        for limit in [Some(2), Some(9)] {
            assert_eq!(
                decode(
                    &fixture.two_layer_codestream,
                    &component_decode_options(limit)
                )
                .unwrap(),
                full
            );
        }
        assert_eq!(
            decode_shape(&fixture.two_layer_codestream, &limited_options).unwrap(),
            decode_shape(&fixture.two_layer_codestream, &full_options).unwrap()
        );

        let mut caller = vec![0xa5; samples.len()];
        let info = limited.info.clone();
        {
            let plane = PlaneMut::new(&mut caller, 32, 32, 32, SampleFormat::U8).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_into(&fixture.two_layer_codestream, &mut target, &limited_options).unwrap();
        }
        assert_eq!(caller, planar_bytes(&oracle)[0]);

        let limited_partial = PartialDecodeOptions {
            max_quality_layers: Some(1),
            ..PartialDecodeOptions::default()
        };
        let full_partial = PartialDecodeOptions::default();
        let partial = decode_partial(&fixture.two_layer_codestream, &limited_partial).unwrap();
        assert_eq!(planar_bytes(&partial), planar_bytes(&oracle));
        assert_eq!(
            decode_partial_info(&fixture.two_layer_codestream, &limited_partial).unwrap(),
            limited.info
        );
        assert_eq!(
            decode_partial_component_info(&fixture.two_layer_codestream, &limited_partial).unwrap(),
            limited.component_info
        );
        for limit in [Some(2), Some(9)] {
            let clamped = PartialDecodeOptions {
                max_quality_layers: limit,
                ..PartialDecodeOptions::default()
            };
            assert_eq!(
                decode_partial(&fixture.two_layer_codestream, &clamped).unwrap(),
                full
            );
            let prepared = prepare_part1_decode(&fixture.two_layer_codestream, &clamped).unwrap();
            assert_eq!(execute_prepared_u8(&prepared, None).0, samples);
            let source = codestream::source::SliceSource::new(&fixture.two_layer_codestream);
            let source_prepared = prepare_part1_decode_from_source(
                &source,
                codestream::Part1ComponentDecodeRequest {
                    component_indices: &[0],
                    region: codestream::TileRegionRequest {
                        x: 0,
                        y: 0,
                        width: 32,
                        height: 32,
                    },
                    discard_levels: 0,
                    max_layers: limit,
                },
            )
            .unwrap();
            assert_eq!(execute_prepared_u8(&source_prepared, None).0, samples);
        }

        let limited_prepared =
            prepare_part1_decode(&fixture.two_layer_codestream, &limited_partial).unwrap();
        let full_prepared =
            prepare_part1_decode(&fixture.two_layer_codestream, &full_partial).unwrap();
        let (limited_prepared_samples, limited_work) = execute_prepared_u8(&limited_prepared, None);
        let (full_prepared_samples, full_work) = execute_prepared_u8(&full_prepared, None);
        assert_eq!(limited_prepared_samples, planar_bytes(&oracle)[0]);
        assert_eq!(full_prepared_samples, samples);
        assert_eq!(
            prepared_part1_preparation_timings(&limited_prepared).packet_headers_parsed,
            prepared_part1_preparation_timings(&full_prepared).packet_headers_parsed
        );
        assert_eq!(
            prepared_part1_preparation_timings(&limited_prepared).packet_headers_parsed,
            6
        );
        assert!(
            prepared_part1_preparation_timings(&limited_prepared).packet_body_bytes_skipped > 0
        );
        assert!(limited_work.tier1_codeword_bytes < full_work.tier1_codeword_bytes);
        let tier1_positions = |work: &codestream::DecodeStageTimings| {
            work.tier1_work_counters
                .cleanup_positions_visited
                .saturating_add(work.tier1_work_counters.significance_positions_visited)
                .saturating_add(work.tier1_work_counters.magnitude_positions_visited)
        };
        assert!(tier1_positions(&limited_work) < tier1_positions(&full_work));

        let limited_source = codestream::source::InstrumentedSource::new(
            codestream::source::SliceSource::new(&fixture.two_layer_codestream),
        );
        let limited_source_prepared = prepare_part1_decode_from_source(
            &limited_source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: codestream::TileRegionRequest {
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                },
                discard_levels: 0,
                max_layers: Some(1),
            },
        )
        .unwrap();
        let (source_samples, source_work) = execute_prepared_u8(&limited_source_prepared, None);
        assert_eq!(source_samples, planar_bytes(&oracle)[0]);
        assert_eq!(
            source_work.tier1_codeword_bytes,
            limited_work.tier1_codeword_bytes
        );
        let skipped_second_layer_bytes = fixture
            .second_layer_body_ranges
            .iter()
            .map(|range| u64::try_from(range.len()).unwrap())
            .sum::<u64>();
        assert!(limited_source.metrics().packet_body_bytes_not_read >= skipped_second_layer_bytes);

        let full_source = codestream::source::InstrumentedSource::new(
            codestream::source::SliceSource::new(&fixture.two_layer_codestream),
        );
        let full_source_prepared = prepare_part1_decode_from_source(
            &full_source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: codestream::TileRegionRequest {
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                },
                discard_levels: 0,
                max_layers: None,
            },
        )
        .unwrap();
        assert_eq!(execute_prepared_u8(&full_source_prepared, None).0, samples);
        assert!(
            limited_source.metrics().source_bytes_returned
                < full_source.metrics().source_bytes_returned
        );
    }

    #[test]
    fn quality_layer_corruption_and_exclusions_fail_closed() {
        let (fixture, _) = native_quality_layer_fixture();
        let limited = component_decode_options(Some(1));
        let full = component_decode_options(None);
        let oracle = decode(&fixture.one_layer_oracle, &full).unwrap();

        let mut ignored_second_layer_corruption = None;
        'second: for range in &fixture.second_layer_body_ranges {
            for offset in range.start..range.end.saturating_sub(1) {
                let mut candidate = fixture.two_layer_codestream.clone();
                candidate[offset] = 0xff;
                candidate[offset + 1] = 0x90;
                if decode(&candidate, &full).is_err()
                    && decode(&candidate, &limited).is_ok_and(|image| image == oracle)
                {
                    ignored_second_layer_corruption = Some(candidate);
                    break 'second;
                }
            }
        }
        assert!(ignored_second_layer_corruption.is_some());

        let mut malformed_second_layer_header = false;
        'header: for offset in &fixture.second_layer_header_offsets {
            for mask in [0x80, 0x40, 0x20, 0x10, 0xff] {
                let mut candidate = fixture.two_layer_codestream.clone();
                candidate[*offset] ^= mask;
                if decode(&candidate, &limited).is_err() {
                    malformed_second_layer_header = true;
                    break 'header;
                }
            }
        }
        assert!(malformed_second_layer_header);

        let mut failing_first_layer = None;
        'first: for range in &fixture.first_layer_body_ranges {
            for offset in range.start..range.end.saturating_sub(1) {
                let mut candidate = fixture.two_layer_codestream.clone();
                candidate[offset] = 0xff;
                candidate[offset + 1] = 0x90;
                if decode(&candidate, &limited).is_err() {
                    failing_first_layer = Some(candidate);
                    break 'first;
                }
            }
        }
        let failing_first_layer = failing_first_layer.expect("first-layer entropy corruption");
        let mut caller = vec![0xa5; 32 * 32];
        let info = oracle.info.clone();
        {
            let plane = PlaneMut::new(&mut caller, 32, 32, 32, SampleFormat::U8).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_into(&failing_first_layer, &mut target, &limited).is_err());
        }
        assert!(caller.iter().all(|sample| *sample == 0xa5));

        let assert_rejected_across_routes = |candidate: &[u8], width: u32, height: u32| {
            let partial = PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..PartialDecodeOptions::default()
            };
            assert!(decode(candidate, &limited).is_err());
            assert!(decode_shape(candidate, &limited).is_err());
            // The profile routes refuse these; the general Part 1 path
            // serves those that it admits, consistently across routes.
            super::general_part1_tests::refused_or_served_by_general_part1(candidate, &partial);
            assert!(prepare_part1_decode(candidate, &partial).is_err());
            assert!(
                prepare_part1_decode_from_source(
                    &codestream::source::SliceSource::new(candidate),
                    codestream::Part1ComponentDecodeRequest {
                        component_indices: &[0],
                        region: codestream::TileRegionRequest {
                            x: 0,
                            y: 0,
                            width,
                            height,
                        },
                        discard_levels: 0,
                        max_layers: Some(1),
                    },
                )
                .is_err()
            );
        };
        let zero = component_decode_options(Some(0));
        assert!(decode(&fixture.two_layer_codestream, &zero).is_err());
        assert!(decode_shape(&fixture.two_layer_codestream, &zero).is_err());
        let zero_partial = PartialDecodeOptions {
            max_quality_layers: Some(0),
            ..PartialDecodeOptions::default()
        };
        assert!(decode_partial(&fixture.two_layer_codestream, &zero_partial).is_err());
        assert!(decode_partial_info(&fixture.two_layer_codestream, &zero_partial).is_err());
        assert!(
            decode_partial_component_info(&fixture.two_layer_codestream, &zero_partial).is_err()
        );
        assert!(prepare_part1_decode(&fixture.two_layer_codestream, &zero_partial).is_err());
        assert!(
            prepare_part1_decode_from_source(
                &codestream::source::SliceSource::new(&fixture.two_layer_codestream),
                codestream::Part1ComponentDecodeRequest {
                    component_indices: &[0],
                    region: codestream::TileRegionRequest {
                        x: 0,
                        y: 0,
                        width: 32,
                        height: 32,
                    },
                    discard_levels: 0,
                    max_layers: Some(0),
                },
            )
            .is_err()
        );
        let container = wrap_grayscale_jp2(&fixture.two_layer_codestream, 32, 32);
        assert_rejected_across_routes(&container, 32, 32);

        let partial_exclusions = [
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 16,
                    height: 32,
                }),
                max_quality_layers: Some(1),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                max_quality_layers: Some(1),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 0 },
                max_quality_layers: Some(1),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                max_quality_layers: Some(1),
                ..PartialDecodeOptions::default()
            },
        ];
        // The profile routes refuse these; the general Part 1 path serves
        // them with the first layer's samples: the matching window of the
        // one-layer oracle codestream's decode.
        let oracle_image = decode(&fixture.one_layer_oracle, &limited).unwrap();
        let oracle = &planar_bytes(&oracle_image)[0];
        let all_layers = component_decode_options(None);
        assert_ne!(
            *oracle,
            planar_bytes(&decode(&fixture.two_layer_codestream, &all_layers).unwrap())[0]
        );
        for options in &partial_exclusions {
            assert!(prepare_part1_decode(&fixture.two_layer_codestream, options).is_err());
            assert!(
                super::general_part1_tests::refused_or_served_by_general_part1(
                    &fixture.two_layer_codestream,
                    options
                )
            );
            let image = decode_partial(&fixture.two_layer_codestream, options).unwrap();
            let window = &image.component_info[0];
            let (x, y, width) = (
                usize::try_from(window.x_origin).unwrap(),
                usize::try_from(window.y_origin).unwrap(),
                usize::try_from(window.width).unwrap(),
            );
            let expected = (y..y + usize::try_from(window.height).unwrap())
                .flat_map(|row| oracle[row * 32 + x..row * 32 + x + width].iter().copied())
                .collect::<Vec<_>>();
            let samples = match image.data {
                ImageData::Planes(mut planes) => planes.swap_remove(0),
                ImageData::Interleaved(samples) => samples,
            };
            assert_eq!(samples, expected, "{options:?}");
        }

        let marker = |bytes: &[u8], marker| marker_offset(bytes, marker, 0);
        let mut structural = Vec::new();
        let mut changed = fixture.two_layer_codestream.clone();
        let siz = marker(&changed, codestream::Marker::Siz);
        changed[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let siz = marker(&changed, codestream::Marker::Siz);
        changed[siz + 40] |= 0x80;
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let siz = marker(&changed, codestream::Marker::Siz);
        changed[siz + 40] = 8;
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let siz = marker(&changed, codestream::Marker::Siz);
        changed[siz + 41] = 2;
        structural.push(changed);
        for (offset, value) in [
            (4, 2),
            (4, 4),
            (5, 1),
            (8, 1),
            (9, 1),
            (10, 3),
            (11, 3),
            (12, 0),
            (12, 1),
            (13, 0),
        ] {
            let mut changed = fixture.two_layer_codestream.clone();
            let cod = marker(&changed, codestream::Marker::Cod);
            changed[cod + offset] = value;
            structural.push(changed);
        }
        let mut changed = fixture.two_layer_codestream.clone();
        let cod = marker(&changed, codestream::Marker::Cod);
        let cod_len = u16::from_be_bytes(changed[cod + 2..cod + 4].try_into().unwrap());
        changed[cod + 4] |= 1;
        changed[cod + 2..cod + 4].copy_from_slice(&(cod_len + 3).to_be_bytes());
        changed.splice(
            cod + 2 + usize::from(cod_len)..cod + 2 + usize::from(cod_len),
            [0x44; 3],
        );
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let cod = marker(&changed, codestream::Marker::Cod);
        changed[cod + 7] = 3;
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let sot = marker(&changed, codestream::Marker::Sot);
        changed.splice(sot..sot, [0xff, 0x53, 0, 9, 0, 0, 2, 4, 4, 0, 1]);
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let qcd = marker(&changed, codestream::Marker::Qcd);
        let qcd_len = usize::from(u16::from_be_bytes(
            changed[qcd + 2..qcd + 4].try_into().unwrap(),
        ));
        let mut qcc = vec![0xff, 0x5d];
        qcc.extend_from_slice(&u16::try_from(qcd_len + 1).unwrap().to_be_bytes());
        qcc.push(0);
        qcc.extend_from_slice(&changed[qcd + 4..qcd + 2 + qcd_len]);
        let sot = marker(&changed, codestream::Marker::Sot);
        changed.splice(sot..sot, qcc);
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let sot = marker(&changed, codestream::Marker::Sot);
        changed.splice(sot..sot, [0xff, 0x50, 0, 6, 0, 0, 0, 0]);
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let sot = marker(&changed, codestream::Marker::Sot);
        changed.splice(sot..sot, [0xff, 0x64, 0, 3, 0]);
        structural.push(changed);
        let mut changed = fixture.two_layer_codestream.clone();
        let sot = marker(&changed, codestream::Marker::Sot);
        changed[sot + 11] = 0;
        structural.push(changed);
        for candidate in &structural {
            assert_rejected_across_routes(candidate, 32, 32);
        }

        let rgb = vec![91_u8; 16 * 16 * 3];
        let multiple_components = codestream::encode_rgb_u8_two_decomp(codestream::RgbU8Encode {
            width: 16,
            height: 16,
            samples: &rgb,
            stride_bytes: 16 * 3,
        })
        .unwrap();
        let declare_two_layers = |mut candidate: Vec<u8>| {
            let cod = marker(&candidate, codestream::Marker::Cod);
            candidate[cod + 6..cod + 8].copy_from_slice(&2_u16.to_be_bytes());
            candidate
        };
        assert_rejected_across_routes(&declare_two_layers(multiple_components), 16, 16);
        let ht = codestream::encode_htj2k_rgb_u8_no_decomp(codestream::RgbU8Encode {
            width: 16,
            height: 16,
            samples: &rgb,
            stride_bytes: 16 * 3,
        })
        .unwrap();
        assert_rejected_across_routes(&declare_two_layers(ht), 16, 16);

        let (multitile, _) = native_multitile_fixture();
        assert_rejected_across_routes(&declare_two_layers(multitile), 131, 99);
        let rendered = DecodeOptions {
            mode: DecodeMode::Rendered,
            max_quality_layers: Some(1),
            ..DecodeOptions::default()
        };
        assert!(decode(&fixture.two_layer_codestream, &rendered).is_err());
    }

    #[test]
    fn native_multitile_partial_regions_tiles_routes_and_work_are_exact() {
        let (fixture, samples) = native_multitile_fixture();
        let full_options = PartialDecodeOptions::default();
        let full = decode_partial(&fixture, &full_options).unwrap();
        assert_eq!((full.info.width, full.info.height), (131, 99));
        assert_eq!(planar_bytes(&full)[0], samples);

        let requests = [
            Region {
                x: 8,
                y: 9,
                width: 20,
                height: 17,
            },
            Region {
                x: 60,
                y: 8,
                width: 10,
                height: 21,
            },
            Region {
                x: 7,
                y: 44,
                width: 23,
                height: 11,
            },
            Region {
                x: 50,
                y: 38,
                width: 30,
                height: 25,
            },
        ];
        for region in requests {
            let decoded = decode_partial(
                &fixture,
                &PartialDecodeOptions {
                    region: Some(region),
                    ..PartialDecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!(planar_bytes(&decoded)[0], crop_u8(&samples, 131, region));
        }

        for (tile, region) in [
            (
                TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                },
                Region {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 48,
                },
            ),
            (
                TileSelection {
                    tile_x: 2,
                    tile_y: 0,
                },
                Region {
                    x: 128,
                    y: 0,
                    width: 3,
                    height: 48,
                },
            ),
            (
                TileSelection {
                    tile_x: 0,
                    tile_y: 2,
                },
                Region {
                    x: 0,
                    y: 96,
                    width: 64,
                    height: 3,
                },
            ),
            (
                TileSelection {
                    tile_x: 2,
                    tile_y: 2,
                },
                Region {
                    x: 128,
                    y: 96,
                    width: 3,
                    height: 3,
                },
            ),
        ] {
            let options = PartialDecodeOptions {
                tile: Some(tile),
                ..PartialDecodeOptions::default()
            };
            let decoded = decode_partial(&fixture, &options).unwrap();
            assert_eq!(
                (decoded.info.width, decoded.info.height),
                (region.width, region.height)
            );
            assert_eq!(planar_bytes(&decoded)[0], crop_u8(&samples, 131, region));
            assert_eq!(
                plan_partial_decode_work(&fixture, &options)
                    .unwrap()
                    .selected_tiles
                    .len(),
                1
            );
        }

        let crossing = Region {
            x: 50,
            y: 38,
            width: 30,
            height: 25,
        };
        let crossing_options = PartialDecodeOptions {
            region: Some(crossing),
            ..PartialDecodeOptions::default()
        };
        let full_plan = plan_partial_decode_work(&fixture, &full_options).unwrap();
        let crossing_plan = plan_partial_decode_work(&fixture, &crossing_options).unwrap();
        assert_eq!(full_plan.selected_tiles.len(), 9);
        assert_eq!(crossing_plan.selected_tiles.len(), 4);
        assert!(!full_plan.full_image_full_resolution_fallback);
        assert!(!crossing_plan.full_image_full_resolution_fallback);
        assert_eq!(
            crossing_plan.evidence,
            PartialDecodePlanEvidence::TrueCodestreamPartialCandidate
        );

        let full_prepared = prepare_part1_decode(&fixture, &full_options).unwrap();
        let crossing_prepared = prepare_part1_decode(&fixture, &crossing_options).unwrap();
        assert_eq!(full_prepared.codestream.selected_tile_count(), 9);
        assert_eq!(crossing_prepared.codestream.selected_tile_count(), 4);
        let (full_prepared_samples, full_work) = execute_prepared_u8(&full_prepared, None);
        let (windowed_samples, windowed_work) = execute_prepared_u8(&crossing_prepared, None);
        let crossing_crop = crop_u8(&samples, 131, crossing);
        assert_eq!(full_prepared_samples, samples);
        assert_eq!(windowed_samples, crossing_crop);
        assert!(windowed_work.windowed_synthesis_component_tiles > 0);
        assert!(windowed_work.executed_code_blocks < full_work.executed_code_blocks);
        assert!(windowed_work.output_samples < full_work.output_samples);
        assert!(
            prepared_part1_preparation_timings(&crossing_prepared).prepared_code_blocks
                < prepared_part1_preparation_timings(&full_prepared).prepared_code_blocks
        );
        let whole_tile = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 1,
                tile_y: 0,
            }),
            ..PartialDecodeOptions::default()
        };
        let whole_tile_prepared = prepare_part1_decode(&fixture, &whole_tile).unwrap();
        let (whole_tile_samples, whole_tile_work) = execute_prepared_u8(&whole_tile_prepared, None);
        assert_eq!(
            whole_tile_samples,
            crop_u8(
                &samples,
                131,
                Region {
                    x: 64,
                    y: 0,
                    width: 64,
                    height: 48,
                }
            )
        );
        assert!(whole_tile_work.full_synthesis_component_tiles > 0);
        assert_eq!(whole_tile_work.windowed_synthesis_component_tiles, 0);

        let all = decode_partial(&fixture, &crossing_options).unwrap();
        let selected = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![0]),
                max_quality_layers: Some(1),
                resolution: ResolutionLevel::Reduced { discard_levels: 0 },
                ..crossing_options.clone()
            },
        )
        .unwrap();
        assert_eq!(selected, all);

        let descriptors = decode_partial_component_info(&fixture, &crossing_options).unwrap();
        let stride = usize::try_from(crossing.width + 9).unwrap();
        let mut padded = vec![0x6d; stride * usize::try_from(crossing.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut padded,
                crossing.width,
                crossing.height,
                stride,
                descriptors[0].sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let info = decode_partial_info(&fixture, &crossing_options).unwrap();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_partial_into(&fixture, &mut target, &crossing_options).unwrap();
        }
        for (row, expected) in padded
            .chunks_exact(stride)
            .zip(crossing_crop.chunks_exact(usize::try_from(crossing.width).unwrap()))
        {
            assert_eq!(&row[..usize::try_from(crossing.width).unwrap()], expected);
            assert!(
                row[usize::try_from(crossing.width).unwrap()..]
                    .iter()
                    .all(|sample| *sample == 0x6d)
            );
        }

        let source = codestream::source::SliceSource::new(&fixture);
        let source_prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: codestream::TileRegionRequest {
                    x: crossing.x,
                    y: crossing.y,
                    width: crossing.width,
                    height: crossing.height,
                },
                discard_levels: 0,
                max_layers: Some(1),
            },
        )
        .unwrap();
        assert_eq!(source_prepared.codestream.selected_tile_count(), 4);
        assert_eq!(execute_prepared_u8(&source_prepared, None).0, crossing_crop);
    }

    #[test]
    fn phase_aligned_native_origins_are_exact_across_partial_routes() {
        let (fixture, samples) = native_origin_multitile_fixture();
        let parsed = codestream::parse(&fixture).unwrap();
        assert_eq!(
            (
                parsed.siz.reference_grid_width,
                parsed.siz.reference_grid_height,
                parsed.siz.image_origin_x,
                parsed.siz.image_origin_y,
                parsed.siz.tile_origin_x,
                parsed.siz.tile_origin_y,
                parsed.siz.tile_width,
                parsed.siz.tile_height,
            ),
            (139, 111, 8, 12, 4, 4, 64, 48)
        );
        assert!(codestream::is_supported_part1_native_multitile_partial_profile(&fixture, &parsed));

        let partial_full = decode_partial(&fixture, &PartialDecodeOptions::default()).unwrap();
        assert_eq!(
            (partial_full.info.width, partial_full.info.height),
            (131, 99)
        );
        assert_eq!(planar_bytes(&partial_full)[0], samples);

        let full = decode(
            &fixture,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!((full.info.width, full.info.height), (131, 99));
        assert_eq!(planar_bytes(&full)[0], samples);
        assert_eq!(
            (
                full.component_info[0].x_origin,
                full.component_info[0].y_origin,
                full.component_info[0].width,
                full.component_info[0].height,
            ),
            (8, 12, 131, 99)
        );

        for region in [
            Region {
                x: 8,
                y: 9,
                width: 20,
                height: 17,
            },
            Region {
                x: 54,
                y: 8,
                width: 12,
                height: 21,
            },
            Region {
                x: 7,
                y: 35,
                width: 23,
                height: 11,
            },
            Region {
                x: 50,
                y: 32,
                width: 30,
                height: 25,
            },
        ] {
            let options = PartialDecodeOptions {
                region: Some(region),
                ..PartialDecodeOptions::default()
            };
            let decoded = decode_partial(&fixture, &options).unwrap();
            assert_eq!(planar_bytes(&decoded)[0], crop_u8(&samples, 131, region));
            let descriptor = decode_partial_component_info(&fixture, &options).unwrap()[0].clone();
            assert_eq!(
                (
                    descriptor.x_origin,
                    descriptor.y_origin,
                    descriptor.width,
                    descriptor.height,
                ),
                (8 + region.x, 12 + region.y, region.width, region.height)
            );
        }

        for (tile, region) in [
            (
                TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                },
                Region {
                    x: 0,
                    y: 0,
                    width: 60,
                    height: 40,
                },
            ),
            (
                TileSelection {
                    tile_x: 2,
                    tile_y: 0,
                },
                Region {
                    x: 124,
                    y: 0,
                    width: 7,
                    height: 40,
                },
            ),
            (
                TileSelection {
                    tile_x: 0,
                    tile_y: 2,
                },
                Region {
                    x: 0,
                    y: 88,
                    width: 60,
                    height: 11,
                },
            ),
            (
                TileSelection {
                    tile_x: 2,
                    tile_y: 2,
                },
                Region {
                    x: 124,
                    y: 88,
                    width: 7,
                    height: 11,
                },
            ),
        ] {
            let options = PartialDecodeOptions {
                tile: Some(tile),
                ..PartialDecodeOptions::default()
            };
            let decoded = decode_partial(&fixture, &options).unwrap();
            assert_eq!(planar_bytes(&decoded)[0], crop_u8(&samples, 131, region));
            assert_eq!(
                plan_partial_decode_work(&fixture, &options)
                    .unwrap()
                    .selected_tiles
                    .len(),
                1
            );
        }

        let crossing = Region {
            x: 50,
            y: 32,
            width: 30,
            height: 25,
        };
        let options = PartialDecodeOptions {
            region: Some(crossing),
            ..PartialDecodeOptions::default()
        };
        assert_eq!(
            decode_partial_info(&fixture, &options).unwrap().width,
            crossing.width
        );
        let plan = plan_partial_decode_work(&fixture, &options).unwrap();
        assert_eq!(plan.selected_tiles.len(), 4);
        assert_eq!(
            (
                plan.selected_resolution.width,
                plan.selected_resolution.height
            ),
            (crossing.width, crossing.height)
        );
        assert!(!plan.full_image_full_resolution_fallback);
        let prepared = prepare_part1_decode(&fixture, &options).unwrap();
        assert_eq!(prepared.codestream.selected_tile_count(), 4);
        assert_eq!(
            (
                prepared.component_info()[0].x_origin,
                prepared.component_info()[0].y_origin,
            ),
            (58, 44)
        );
        let (prepared_samples, work) = execute_prepared_u8(&prepared, None);
        let expected = crop_u8(&samples, 131, crossing);
        assert_eq!(prepared_samples, expected);
        assert!(work.executed_code_blocks > 0);
        assert!(work.windowed_synthesis_component_tiles > 0);

        let stride = usize::try_from(crossing.width + 9).unwrap();
        let mut padded = vec![0x6d; stride * usize::try_from(crossing.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut padded,
                crossing.width,
                crossing.height,
                stride,
                SampleFormat::U8,
            )
            .unwrap();
            let mut planes = [plane];
            let info = decode_partial_info(&fixture, &options).unwrap();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_partial_into(&fixture, &mut target, &options).unwrap();
        }
        for (actual, expected) in padded
            .chunks_exact(stride)
            .zip(expected.chunks_exact(usize::try_from(crossing.width).unwrap()))
        {
            assert_eq!(&actual[..expected.len()], expected);
            assert!(
                actual[expected.len()..]
                    .iter()
                    .all(|sample| *sample == 0x6d)
            );
        }

        let source = codestream::source::SliceSource::new(&fixture);
        let source_prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: codestream::TileRegionRequest {
                    x: crossing.x,
                    y: crossing.y,
                    width: crossing.width,
                    height: crossing.height,
                },
                discard_levels: 0,
                max_layers: Some(1),
            },
        )
        .unwrap();
        assert_eq!(source_prepared.codestream.selected_tile_count(), 4);
        assert_eq!(
            (
                source_prepared.component_info()[0].x_origin,
                source_prepared.component_info()[0].y_origin,
            ),
            (58, 44)
        );
        assert_eq!(execute_prepared_u8(&source_prepared, None).0, expected);

        let clipped_tile_options = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 2,
                tile_y: 2,
            }),
            ..PartialDecodeOptions::default()
        };
        let clipped_tile_prepared = prepare_part1_decode(&fixture, &clipped_tile_options).unwrap();
        let (clipped_tile_samples, clipped_tile_work) =
            execute_prepared_u8(&clipped_tile_prepared, None);
        assert_eq!(
            clipped_tile_samples,
            crop_u8(
                &samples,
                131,
                Region {
                    x: 124,
                    y: 88,
                    width: 7,
                    height: 11,
                }
            )
        );
        assert!(clipped_tile_work.full_synthesis_component_tiles > 0);
        assert_eq!(clipped_tile_work.windowed_synthesis_component_tiles, 0);
    }

    #[test]
    fn native_multitile_partial_partition_stitches_to_one_call() {
        let (fixture, samples) = native_multitile_fixture();
        let whole = Region {
            x: 50,
            y: 38,
            width: 30,
            height: 25,
        };
        let mut stitched = vec![0_u8; usize::try_from(whole.width * whole.height).unwrap()];
        for part in [
            Region {
                x: 50,
                y: 38,
                width: 14,
                height: 10,
            },
            Region {
                x: 64,
                y: 38,
                width: 16,
                height: 10,
            },
            Region {
                x: 50,
                y: 48,
                width: 14,
                height: 15,
            },
            Region {
                x: 64,
                y: 48,
                width: 16,
                height: 15,
            },
        ] {
            let decoded = decode_partial(
                &fixture,
                &PartialDecodeOptions {
                    region: Some(part),
                    ..PartialDecodeOptions::default()
                },
            )
            .unwrap();
            let local_x = usize::try_from(part.x - whole.x).unwrap();
            let local_y = usize::try_from(part.y - whole.y).unwrap();
            let width = usize::try_from(part.width).unwrap();
            for (row, source) in planar_bytes(&decoded)[0].chunks_exact(width).enumerate() {
                let start = (local_y + row) * usize::try_from(whole.width).unwrap() + local_x;
                stitched[start..start + width].copy_from_slice(source);
            }
        }
        assert_eq!(stitched, crop_u8(&samples, 131, whole));
        let one_call = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(whole),
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(stitched, planar_bytes(&one_call)[0]);
    }

    #[test]
    fn phase_aligned_native_origin_partition_stitches_to_one_call() {
        let (fixture, samples) = native_origin_multitile_fixture();
        let whole = Region {
            x: 50,
            y: 32,
            width: 30,
            height: 25,
        };
        let mut stitched = vec![0_u8; usize::try_from(whole.width * whole.height).unwrap()];
        for part in [
            Region {
                x: 50,
                y: 32,
                width: 10,
                height: 8,
            },
            Region {
                x: 60,
                y: 32,
                width: 20,
                height: 8,
            },
            Region {
                x: 50,
                y: 40,
                width: 10,
                height: 17,
            },
            Region {
                x: 60,
                y: 40,
                width: 20,
                height: 17,
            },
        ] {
            let decoded = decode_partial(
                &fixture,
                &PartialDecodeOptions {
                    region: Some(part),
                    ..PartialDecodeOptions::default()
                },
            )
            .unwrap();
            let local_x = usize::try_from(part.x - whole.x).unwrap();
            let local_y = usize::try_from(part.y - whole.y).unwrap();
            let width = usize::try_from(part.width).unwrap();
            for (row, source) in planar_bytes(&decoded)[0].chunks_exact(width).enumerate() {
                let start = (local_y + row) * usize::try_from(whole.width).unwrap() + local_x;
                stitched[start..start + width].copy_from_slice(source);
            }
        }
        assert_eq!(stitched, crop_u8(&samples, 131, whole));
        let one_call = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(whole),
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(stitched, planar_bytes(&one_call)[0]);
    }

    fn marker_offset(input: &[u8], marker: codestream::Marker, occurrence: usize) -> usize {
        codestream::parse(input)
            .unwrap()
            .markers
            .iter()
            .filter(|segment| segment.marker == marker)
            .nth(occurrence)
            .unwrap()
            .offset
    }

    fn insert_before_first_sot(mut input: Vec<u8>, segment: &[u8]) -> Vec<u8> {
        let sot = marker_offset(&input, codestream::Marker::Sot, 0);
        input.splice(sot..sot, segment.iter().copied());
        input
    }

    fn insert_first_tile_header_segment(mut input: Vec<u8>, segment: &[u8]) -> Vec<u8> {
        let sot = marker_offset(&input, codestream::Marker::Sot, 0);
        let sod = marker_offset(&input, codestream::Marker::Sod, 0);
        let psot = u32::from_be_bytes(input[sot + 6..sot + 10].try_into().unwrap());
        input[sot + 6..sot + 10].copy_from_slice(
            &psot
                .checked_add(u32::try_from(segment.len()).unwrap())
                .unwrap()
                .to_be_bytes(),
        );
        input.splice(sod..sod, segment.iter().copied());
        input
    }

    fn assert_partial_rejected_without_mutation(
        input: &[u8],
        options: &PartialDecodeOptions,
        target_info: &ImageInfo,
    ) {
        let stride = usize::try_from(target_info.width).unwrap() + 7;
        let mut samples = vec![0x9b; stride * usize::try_from(target_info.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut samples,
                target_info.width,
                target_info.height,
                stride,
                target_info.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: target_info,
                planes: &mut planes,
            };
            assert!(
                decode_partial_into(input, &mut target, options).is_err(),
                "request unexpectedly succeeded: {options:?}"
            );
        }
        assert!(samples.iter().all(|sample| *sample == 0x9b));
    }

    /// The native routes refuse `options` for `input`: every route refuses
    /// it without writing the target, or the general Part 1 path, which runs
    /// after the native routes, serves it consistently across routes.
    fn assert_native_partial_rejected_across_routes(
        input: &[u8],
        options: &PartialDecodeOptions,
        target_info: &ImageInfo,
    ) {
        assert!(prepare_part1_decode(input, options).is_err());
        if !super::general_part1_tests::refused_or_served_by_general_part1(input, options) {
            assert_partial_rejected_without_mutation(input, options, target_info);
        }
    }

    fn assert_native_origin_source_rejected(input: &[u8], region: Region) {
        let source = codestream::source::SliceSource::new(input);
        assert!(
            prepare_part1_decode_from_source(
                &source,
                codestream::Part1ComponentDecodeRequest {
                    component_indices: &[0],
                    region: codestream::TileRegionRequest {
                        x: region.x,
                        y: region.y,
                        width: region.width,
                        height: region.height,
                    },
                    discard_levels: 0,
                    max_layers: Some(1),
                },
            )
            .is_err()
        );
    }

    fn set_siz_u32(input: &mut [u8], field_offset: usize, value: u32) {
        let siz = marker_offset(input, codestream::Marker::Siz, 0);
        input[siz + field_offset..siz + field_offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    #[test]
    fn native_origin_partial_rejects_unaligned_geometry_and_prior_exclusions_across_routes() {
        let (fixture, _) = native_origin_multitile_fixture();
        let region = Region {
            x: 50,
            y: 32,
            width: 30,
            height: 25,
        };
        let options = PartialDecodeOptions {
            region: Some(region),
            ..PartialDecodeOptions::default()
        };
        let target_info = decode_partial_info(&fixture, &options).unwrap();

        let mut candidates = Vec::new();
        for (field, end_field, origin, end) in [
            (14, 6, 9, 140),
            (14, 6, 10, 141),
            (18, 10, 13, 112),
            (18, 10, 14, 113),
        ] {
            let mut candidate = fixture.clone();
            set_siz_u32(&mut candidate, field, origin);
            set_siz_u32(&mut candidate, end_field, end);
            candidates.push(candidate);
        }
        for (field, origin) in [(30, 5), (30, 6), (34, 5), (34, 6)] {
            let mut candidate = fixture.clone();
            set_siz_u32(&mut candidate, field, origin);
            candidates.push(candidate);
        }
        for (field, extent) in [(22, 62), (26, 46)] {
            let mut candidate = fixture.clone();
            set_siz_u32(&mut candidate, field, extent);
            candidates.push(candidate);
        }
        for (field, origin) in [(30, 12), (34, 16)] {
            let mut candidate = fixture.clone();
            set_siz_u32(&mut candidate, field, origin);
            candidates.push(candidate);
        }

        let siz = marker_offset(&fixture, codestream::Marker::Siz, 0);
        let cod = marker_offset(&fixture, codestream::Marker::Cod, 0);
        let mut signed = fixture.clone();
        signed[siz + 40] |= 0x80;
        candidates.push(signed);
        let mut subsampled = fixture.clone();
        subsampled[siz + 41] = 2;
        candidates.push(subsampled);
        let mut irreversible = fixture.clone();
        irreversible[cod + 13] = 0;
        candidates.push(irreversible);
        let mut two_layers = fixture.clone();
        two_layers[cod + 6..cod + 8].copy_from_slice(&2_u16.to_be_bytes());
        candidates.push(two_layers);
        candidates.push(insert_before_first_sot(
            fixture.clone(),
            &[0xff, 0x60, 0, 3, 0],
        ));
        candidates.push(insert_before_first_sot(
            fixture.clone(),
            &[0xff, 0x64, 0, 2],
        ));
        let mut bytes_after_eoc = fixture.clone();
        bytes_after_eoc.extend_from_slice(&[0, 1]);
        candidates.push(bytes_after_eoc);

        for candidate in candidates {
            if let Ok(parsed) = codestream::parse(&candidate) {
                assert!(
                    !codestream::is_supported_part1_native_multitile_partial_profile(
                        &candidate, &parsed,
                    )
                );
            }
            assert_native_partial_rejected_across_routes(&candidate, &options, &target_info);
            assert_native_origin_source_rejected(&candidate, region);
        }

        let jp2 = jp2_wrapped_native_multitile_fixture(&fixture);
        assert_native_partial_rejected_across_routes(&jp2, &options, &target_info);
        assert_native_origin_source_rejected(&jp2, region);
        for excluded in [
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..options.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(2),
                ..options.clone()
            },
        ] {
            assert_native_partial_rejected_across_routes(&fixture, &excluded, &target_info);
        }
        let missing = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![1]),
            ..options.clone()
        };
        assert!(decode_partial(&fixture, &missing).is_err());
        assert_partial_rejected_without_mutation(&fixture, &missing, &target_info);
    }

    #[test]
    fn native_origin_partial_selected_corruption_is_atomic_and_unselected_is_ignored() {
        let (fixture, _) = native_origin_multitile_fixture();
        let tile_options = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 2,
                tile_y: 2,
            }),
            ..PartialDecodeOptions::default()
        };
        let target_info = decode_partial_info(&fixture, &tile_options).unwrap();

        let mut bad_psot = fixture.clone();
        let selected_sot = marker_offset(&bad_psot, codestream::Marker::Sot, 8);
        bad_psot[selected_sot + 6..selected_sot + 10].copy_from_slice(&13_u32.to_be_bytes());
        assert_partial_rejected_without_mutation(&bad_psot, &tile_options, &target_info);

        let mut bad_selected_packet = fixture.clone();
        let selected_payload = codestream::parse(&bad_selected_packet)
            .unwrap()
            .tiles
            .iter()
            .find(|tile| tile.tile_index == 8)
            .and_then(|tile| tile.payload_offset)
            .unwrap();
        bad_selected_packet[selected_payload] = 0xff;
        assert_partial_rejected_without_mutation(&bad_selected_packet, &tile_options, &target_info);

        let expected = decode_partial(&fixture, &tile_options).unwrap();
        let mut bad_unselected_packet = fixture.clone();
        let unselected_payload = codestream::parse(&bad_unselected_packet)
            .unwrap()
            .tiles
            .iter()
            .find(|tile| tile.tile_index == 0)
            .and_then(|tile| tile.payload_offset)
            .unwrap();
        bad_unselected_packet[unselected_payload] = 0xff;
        assert_eq!(
            decode_partial(&bad_unselected_packet, &tile_options).unwrap(),
            expected
        );

        let selected_region = codestream::TileRegionRequest {
            x: 124,
            y: 88,
            width: 7,
            height: 11,
        };
        let source = codestream::source::SliceSource::new(&bad_unselected_packet);
        let source_prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &[0],
                region: selected_region,
                discard_levels: 0,
                max_layers: Some(1),
            },
        )
        .unwrap();
        assert_eq!(source_prepared.codestream.selected_tile_count(), 1);
        assert_eq!(
            execute_prepared_u8(&source_prepared, None).0,
            planar_bytes(&expected)[0]
        );
    }

    #[test]
    fn native_multitile_partial_preflight_is_atomic_and_profile_is_narrow() {
        let (fixture, _) = native_multitile_fixture();
        let region = Region {
            x: 50,
            y: 38,
            width: 30,
            height: 25,
        };
        let options = PartialDecodeOptions {
            region: Some(region),
            ..PartialDecodeOptions::default()
        };
        let target_info = decode_partial_info(&fixture, &options).unwrap();

        let jp2 = jp2_wrapped_native_multitile_fixture(&fixture);
        assert_eq!(
            inspect(&jp2, &InspectOptions::default()).unwrap().format,
            InputFormat::Jp2
        );
        assert_native_partial_rejected_across_routes(&jp2, &options, &target_info);

        for excluded in [
            PartialDecodeOptions {
                region: Some(region),
                tile: Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                }),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 1,
                }),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 130,
                    y: 98,
                    width: 2,
                    height: 2,
                }),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                region: None,
                tile: Some(TileSelection {
                    tile_x: 3,
                    tile_y: 0,
                }),
                ..PartialDecodeOptions::default()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(0),
                ..options.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![]),
                ..options.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![1]),
                ..options.clone()
            },
        ] {
            assert!(decode_partial(&fixture, &excluded).is_err());
            assert_partial_rejected_without_mutation(&fixture, &excluded, &target_info);
        }
        for excluded in [
            PartialDecodeOptions {
                max_quality_layers: Some(2),
                ..options.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..options.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![0, 0]),
                ..options.clone()
            },
        ] {
            assert_native_partial_rejected_across_routes(&fixture, &excluded, &target_info);
        }
        let interleaved_info = ImageInfo::new(
            region.width,
            region.height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let interleaved_stride = usize::try_from(region.width).unwrap() + 7;
        let mut interleaved =
            vec![0x9b; interleaved_stride * usize::try_from(region.height).unwrap()];
        {
            let mut target = ImageViewMut::Interleaved {
                info: &interleaved_info,
                samples: &mut interleaved,
                stride_bytes: interleaved_stride,
            };
            decode_partial_into(&fixture, &mut target, &options).unwrap();
        }
        let ImageData::Planes(planes) = decode_partial(&fixture, &options).unwrap().data else {
            panic!("planar output expected");
        };
        let width = usize::try_from(region.width).unwrap();
        for (row, expected) in planes[0].chunks(width).enumerate() {
            let start = row * interleaved_stride;
            assert_eq!(&interleaved[start..start + width], expected);
            assert!(
                interleaved[start + width..start + interleaved_stride]
                    .iter()
                    .all(|sample| *sample == 0x9b)
            );
        }

        let tile_options = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 2,
                tile_y: 2,
            }),
            ..PartialDecodeOptions::default()
        };
        let tile_info = decode_partial_info(&fixture, &tile_options).unwrap();
        for occurrence in [0_usize, 8] {
            let mut bad_psot = fixture.clone();
            let sot = marker_offset(&bad_psot, codestream::Marker::Sot, occurrence);
            bad_psot[sot + 6..sot + 10].copy_from_slice(&13_u32.to_be_bytes());
            assert_partial_rejected_without_mutation(&bad_psot, &tile_options, &tile_info);
        }
        let mut bad_selected_packet = fixture.clone();
        let payload = codestream::parse(&bad_selected_packet)
            .unwrap()
            .tiles
            .iter()
            .find(|tile| tile.tile_index == 8)
            .and_then(|tile| tile.payload_offset)
            .unwrap();
        bad_selected_packet[payload] = 0xff;
        assert_partial_rejected_without_mutation(&bad_selected_packet, &tile_options, &tile_info);

        let expected_selected_tile = decode_partial(&fixture, &tile_options).unwrap();
        let mut bad_unselected_packet = fixture.clone();
        let unselected_payload = codestream::parse(&bad_unselected_packet)
            .unwrap()
            .tiles
            .iter()
            .find(|tile| tile.tile_index == 0)
            .and_then(|tile| tile.payload_offset)
            .unwrap();
        bad_unselected_packet[unselected_payload] = 0xff;
        assert_eq!(
            decode_partial(&bad_unselected_packet, &tile_options).unwrap(),
            expected_selected_tile
        );

        let siz = marker_offset(&fixture, codestream::Marker::Siz, 0);
        let cod = marker_offset(&fixture, codestream::Marker::Cod, 0);
        let mut nearby = Vec::new();

        let lsiz = usize::from(u16::from_be_bytes(
            fixture[siz + 2..siz + 4].try_into().unwrap(),
        ));
        let siz_segment = fixture[siz..siz + 2 + lsiz].to_vec();
        let mut duplicate_main_siz = fixture.clone();
        duplicate_main_siz.splice(cod..cod, siz_segment.iter().copied());
        assert!(matches!(
            codestream::parse(&duplicate_main_siz),
            Err(codestream::CodestreamError::InvalidMarker {
                marker: Some(codestream::Marker::Siz),
                ..
            })
        ));
        nearby.push(duplicate_main_siz);
        let tile_header_siz = insert_first_tile_header_segment(fixture.clone(), &siz_segment);
        assert!(matches!(
            codestream::parse(&tile_header_siz),
            Err(codestream::CodestreamError::InvalidMarker {
                marker: Some(codestream::Marker::Siz),
                ..
            })
        ));
        nearby.push(tile_header_siz);
        let mut bytes_after_eoc = fixture.clone();
        bytes_after_eoc.extend_from_slice(&[0, 1]);
        let parsed_bytes_after_eoc = codestream::parse(&bytes_after_eoc).unwrap();
        assert!(
            !codestream::is_supported_part1_native_multitile_partial_profile(
                &bytes_after_eoc,
                &parsed_bytes_after_eoc,
            )
        );
        nearby.push(bytes_after_eoc);

        let mut nonzero_origin = fixture.clone();
        nonzero_origin[siz + 6..siz + 10].copy_from_slice(&132_u32.to_be_bytes());
        nonzero_origin[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        nonzero_origin[siz + 30..siz + 34].copy_from_slice(&1_u32.to_be_bytes());
        nearby.push(nonzero_origin);

        let mut signed = fixture.clone();
        signed[siz + 42] |= 0x80;
        nearby.push(signed);
        let mut high_precision = fixture.clone();
        high_precision[siz + 42] = 8;
        nearby.push(high_precision);
        let mut subsampled = fixture.clone();
        subsampled[siz + 43] = 2;
        nearby.push(subsampled);
        let mut mct = fixture.clone();
        mct[cod + 8] = 1;
        nearby.push(mct);
        let mut irreversible = fixture.clone();
        irreversible[cod + 13] = 0;
        nearby.push(irreversible);
        let mut two_layers = fixture.clone();
        two_layers[cod + 6..cod + 8].copy_from_slice(&2_u16.to_be_bytes());
        nearby.push(two_layers);
        let mut rlcp = fixture.clone();
        rlcp[cod + 5] = 1;
        nearby.push(rlcp);
        let mut sop = fixture.clone();
        sop[cod + 4] |= 0x02;
        nearby.push(sop);
        let mut fragmented = fixture.clone();
        let first_sot = marker_offset(&fragmented, codestream::Marker::Sot, 0);
        fragmented[first_sot + 11] = 2;
        nearby.push(fragmented);

        nearby.push(insert_main_coc(fixture.clone(), [2, 4, 4, 0, 1]));
        let qcd = marker_offset(&fixture, codestream::Marker::Qcd, 0);
        let lqcd = usize::from(u16::from_be_bytes(
            fixture[qcd + 2..qcd + 4].try_into().unwrap(),
        ));
        let qcd_payload = &fixture[qcd + 4..qcd + 2 + lqcd];
        let mut qcc = vec![0xff, 0x5d];
        qcc.extend_from_slice(&u16::try_from(qcd_payload.len() + 3).unwrap().to_be_bytes());
        qcc.push(0);
        qcc.extend_from_slice(qcd_payload);
        nearby.push(insert_before_first_sot(fixture.clone(), &qcc));
        nearby.push(insert_before_first_sot(
            fixture.clone(),
            &[0xff, 0x60, 0, 3, 0],
        ));
        nearby.push(insert_first_tile_header_segment(
            fixture.clone(),
            &[0xff, 0x53, 0, 9, 0, 0, 2, 4, 4, 0, 1],
        ));

        let rgb_samples = (0..131_u32 * 99)
            .flat_map(|sample| {
                let value = u8::try_from((sample * 17 + 3) % 251).unwrap();
                [value, value.wrapping_add(1), value.wrapping_add(2)]
            })
            .collect::<Vec<_>>();
        nearby.push(
            codestream::encode_rgb_u8_two_decomp_multitile(
                codestream::RgbU8Encode {
                    width: 131,
                    height: 99,
                    samples: &rgb_samples,
                    stride_bytes: 131 * 3,
                },
                codestream::TileSize {
                    width: 64,
                    height: 48,
                },
            )
            .unwrap(),
        );

        for candidate in nearby {
            if let Ok(parsed) = codestream::parse(&candidate) {
                assert!(
                    !codestream::is_supported_part1_native_multitile_partial_profile(
                        &candidate, &parsed,
                    )
                );
            }
            assert_native_partial_rejected_across_routes(&candidate, &options, &target_info);
        }
    }

    #[test]
    fn full_decode_into_rejects_subsampled_native_planes_without_mutation() {
        let (fixture, _) = subsampled_fixture(9, 5);
        let options = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![1]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let info = decode_shape(&fixture, &options)
            .unwrap()
            .image_info()
            .unwrap();
        assert_eq!((info.width, info.height, info.components), (9, 5, 1));
        let mut samples = vec![0x6d; 45];
        {
            let plane = PlaneMut::new(&mut samples, 9, 5, 9, info.sample_format).unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_into(&fixture, &mut target, &options).is_err());
        }
        assert!(samples.iter().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn jp2_default_image_planning_preserves_native_output_and_rejects_projection_atomically() {
        let (fixture, expected) = subsampled_fixture(9, 5);
        let native = decode_partial(&fixture, &PartialDecodeOptions::default()).unwrap();
        assert_eq!(planar_bytes(&native), expected.as_slice());

        let rendered = DecodeOptions::default();
        assert!(matches!(
            decode(&fixture, &rendered),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));

        let jp2 = wrap_rgb_jp2(&fixture, 9, 5);
        let metadata = inspect(&jp2, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.format, InputFormat::Jp2);
        let codestream_bytes = primary_part1_codestream_bytes(&jp2, &metadata)
            .unwrap()
            .unwrap();
        let parsed = codestream::parse(codestream_bytes).unwrap();
        let selected = jp2_default_image_geometry(&parsed).unwrap();
        assert_eq!(selected.spacing(), 1);
        assert_eq!(
            (
                selected.bounds().x0(),
                selected.bounds().y0(),
                selected.width(),
                selected.height(),
            ),
            (0, 0, 9, 5)
        );
        assert!(matches!(
            decode(&jp2, &rendered),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));

        let info = ImageInfo::new(
            9,
            5,
            3,
            SampleFormat::U8,
            ColorModel::Rgb,
            ComponentLayout::Planar,
        )
        .unwrap();
        let mut buffers = [vec![0x6d; 45], vec![0x6d; 45], vec![0x6d; 45]];
        {
            let mut planes = buffers
                .iter_mut()
                .map(|samples| PlaneMut::new(samples, 9, 5, 9, SampleFormat::U8).unwrap())
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(&jp2, &mut target, &rendered),
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ..
                })
            ));
        }
        assert!(buffers.iter().flatten().all(|sample| *sample == 0x6d));
    }

    #[test]
    fn raw_part1_does_not_select_jp2_default_image_geometry_or_change_error_precedence() {
        let sample = [0x2a];
        let mut fixture = codestream::encode_planar_u8_subsampled_no_decomp_test_fixture(
            1,
            1,
            &[codestream::SubsampledU8TestComponent {
                horizontal_separation: 2,
                vertical_separation: 2,
                samples: &sample,
            }],
        )
        .unwrap();
        let siz = marker_offset(&fixture, codestream::Marker::Siz, 0);
        fixture[siz + 6..siz + 10].copy_from_slice(&2_u32.to_be_bytes());
        fixture[siz + 10..siz + 14].copy_from_slice(&2_u32.to_be_bytes());
        fixture[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        fixture[siz + 18..siz + 22].copy_from_slice(&1_u32.to_be_bytes());
        fixture[siz + 22..siz + 26].copy_from_slice(&2_u32.to_be_bytes());
        fixture[siz + 26..siz + 30].copy_from_slice(&2_u32.to_be_bytes());

        let parsed = codestream::parse(&fixture).unwrap();
        assert!(
            codestream::geometry::CommonGridPlan::new(
                parsed.siz.image_reference_rect().unwrap(),
                &parsed.siz.components,
            )
            .is_err()
        );
        let raw_error = decode(&fixture, &DecodeOptions::default()).unwrap_err();
        assert!(
            matches!(
                raw_error,
                J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ref detail,
                } if detail == "native subsampled component decode currently requires zero image and tile origins"
            ),
            "{raw_error:?}"
        );

        let jp2 = wrap_grayscale_jp2(&fixture, 1, 1);
        assert!(matches!(
            decode(&jp2, &DecodeOptions::default()),
            Err(J2kError::InvalidInput {
                offset: None,
                message,
            }) if message == "codestream size overflowed parser limits"
        ));
    }

    #[test]
    fn subsampled_zero_discard_matches_full_owned_caller_and_info() {
        let (fixture, _) = subsampled_fixture(9, 5);
        let full_options = PartialDecodeOptions::default();
        let zero_discard_options = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 0 },
            ..PartialDecodeOptions::default()
        };
        let full_info = decode_partial_info(&fixture, &full_options).unwrap();
        let zero_discard_info = decode_partial_info(&fixture, &zero_discard_options).unwrap();
        assert_eq!(zero_discard_info, full_info);
        let full_components = decode_partial_component_info(&fixture, &full_options).unwrap();
        let zero_discard_components =
            decode_partial_component_info(&fixture, &zero_discard_options).unwrap();
        assert_eq!(zero_discard_components, full_components);

        let full = decode_partial(&fixture, &full_options).unwrap();
        let zero_discard = decode_partial(&fixture, &zero_discard_options).unwrap();
        assert_eq!(zero_discard, full);

        let mut caller_buffers = zero_discard_components
            .iter()
            .map(|component| {
                vec![0xa5; usize::try_from(component.width * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut caller_planes = caller_buffers
                .iter_mut()
                .zip(&zero_discard_components)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &zero_discard_info,
                planes: &mut caller_planes,
            };
            decode_partial_into(&fixture, &mut target, &zero_discard_options).unwrap();
        }
        assert_eq!(caller_buffers, planar_bytes(&full));
    }

    #[test]
    fn reduced_subsampled_full_request_preserves_per_component_geometry() {
        let fixture = reduced_subsampled_fixture(129, 67);
        let options = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..PartialDecodeOptions::default()
        };
        let info = decode_partial_info(&fixture, &options).unwrap();
        assert_eq!((info.width, info.height, info.components), (65, 34, 3));
        let descriptors = decode_partial_component_info(&fixture, &options).unwrap();
        assert_eq!(
            descriptors
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(0), 0, 0, 65, 34, 1, 1),
                (Some(1), 0, 0, 33, 34, 2, 1),
                (Some(2), 0, 0, 33, 17, 2, 2),
            ]
        );
        let decoded = decode_partial(&fixture, &options).unwrap();
        assert_eq!(
            decode_partial_with_route(&fixture, &options).unwrap(),
            (decoded.clone(), DecodeRoute::ProfileScoped)
        );
        assert_eq!(decoded.info, info);
        assert_eq!(decoded.component_info, descriptors);
        assert_eq!(planar_bytes(&decoded)[0].len(), 65 * 34);
        assert_eq!(planar_bytes(&decoded)[1].len(), 33 * 34);
        assert_eq!(planar_bytes(&decoded)[2].len(), 33 * 17);
    }

    #[test]
    fn reduced_subsampled_region_crop_stitch_routes_and_work_are_consistent() {
        let fixture = reduced_subsampled_fixture(257, 131);
        let reduced = ResolutionLevel::Reduced { discard_levels: 1 };
        let full_options = PartialDecodeOptions {
            resolution: reduced,
            ..PartialDecodeOptions::default()
        };
        let region = Region {
            x: 64,
            y: 32,
            width: 128,
            height: 64,
        };
        let region_options = PartialDecodeOptions {
            region: Some(region),
            resolution: reduced,
            ..PartialDecodeOptions::default()
        };
        let full = decode_partial(&fixture, &full_options).unwrap();
        let strict = decode_partial(&fixture, &region_options).unwrap();
        let work_plan = plan_partial_decode_work(&fixture, &region_options).unwrap();
        assert!(!work_plan.full_image_full_resolution_fallback);
        assert_eq!(work_plan.selected_resolution.discard_levels, 1);
        assert_eq!(
            (
                work_plan.selected_resolution.width,
                work_plan.selected_resolution.height
            ),
            (64, 32)
        );
        assert_eq!((strict.info.width, strict.info.height), (64, 32));
        assert_eq!(
            strict
                .component_info
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(0), 32, 16, 64, 32, 1, 1),
                (Some(1), 16, 16, 32, 32, 2, 1),
                (Some(2), 16, 8, 32, 16, 2, 2),
            ]
        );
        for ((strict_plane, strict_info), (full_plane, full_info)) in planar_bytes(&strict)
            .iter()
            .zip(&strict.component_info)
            .zip(planar_bytes(&full).iter().zip(&full.component_info))
        {
            let x = usize::try_from(strict_info.x_origin - full_info.x_origin).unwrap();
            let y = usize::try_from(strict_info.y_origin - full_info.y_origin).unwrap();
            let width = usize::try_from(strict_info.width).unwrap();
            let full_width = usize::try_from(full_info.width).unwrap();
            let expected = (0..usize::try_from(strict_info.height).unwrap())
                .flat_map(|row| {
                    let start = (y + row) * full_width + x;
                    full_plane[start..start + width].iter().copied()
                })
                .collect::<Vec<_>>();
            assert_eq!(strict_plane, &expected);
        }

        let left = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 128,
                    height: 131,
                }),
                resolution: reduced,
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let right = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 128,
                    y: 0,
                    width: 129,
                    height: 131,
                }),
                resolution: reduced,
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        for component in 0..3 {
            let full_info = &full.component_info[component];
            let left_info = &left.component_info[component];
            let right_info = &right.component_info[component];
            assert_eq!(left_info.x_origin + left_info.width, right_info.x_origin);
            assert_eq!(left_info.width + right_info.width, full_info.width);
            let left_width = usize::try_from(left_info.width).unwrap();
            let right_width = usize::try_from(right_info.width).unwrap();
            let stitched = (0..usize::try_from(full_info.height).unwrap())
                .flat_map(|row| {
                    planar_bytes(&left)[component][row * left_width..(row + 1) * left_width]
                        .iter()
                        .chain(
                            &planar_bytes(&right)[component]
                                [row * right_width..(row + 1) * right_width],
                        )
                        .copied()
                })
                .collect::<Vec<_>>();
            assert_eq!(stitched, planar_bytes(&full)[component]);
        }

        let descriptors = strict.component_info.clone();
        let mut padded = descriptors
            .iter()
            .map(|component| {
                vec![0xa5; usize::try_from((component.width + 7) * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut planes = padded
                .iter_mut()
                .zip(&descriptors)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width + 7).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &strict.info,
                planes: &mut planes,
            };
            decode_partial_into(&fixture, &mut target, &region_options).unwrap();
        }
        for ((buffer, descriptor), expected) in
            padded.iter().zip(&descriptors).zip(planar_bytes(&strict))
        {
            let width = usize::try_from(descriptor.width).unwrap();
            let stride = width + 7;
            let actual = buffer
                .chunks_exact(stride)
                .flat_map(|row| row[..width].iter().copied())
                .collect::<Vec<_>>();
            assert_eq!(&actual, expected);
            assert!(
                buffer
                    .chunks_exact(stride)
                    .all(|row| row[width..].iter().all(|sample| *sample == 0xa5))
            );
        }

        let execute = |prepared: &PreparedPart1Decode<'_>| {
            let mut buffers = prepared
                .component_info()
                .iter()
                .map(|component| {
                    vec![0_u8; usize::try_from(component.width * component.height).unwrap()]
                })
                .collect::<Vec<_>>();
            let timings = {
                let mut planes = buffers
                    .iter_mut()
                    .zip(prepared.component_info())
                    .map(|(samples, component)| {
                        PlaneMut::new(
                            samples,
                            component.width,
                            component.height,
                            usize::try_from(component.width).unwrap(),
                            component.sample_format,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>();
                let mut target = ImageViewMut::Planar {
                    info: prepared.info(),
                    planes: &mut planes,
                };
                execute_prepared_part1_decode_into_with_workspace(
                    prepared,
                    &mut target,
                    &mut Part1DecodeWorkspace::new(),
                    codestream::PreparedPart1ExecutionOptions {
                        instrumentation: codestream::DecodeInstrumentation::WorkCounters,
                        parallelism: codestream::DecodeExecutionParallelism::Serial,
                        ..codestream::PreparedPart1ExecutionOptions::default()
                    },
                )
                .unwrap()
            };
            (buffers, timings)
        };
        let full_prepared = prepare_part1_decode(&fixture, &full_options).unwrap();
        let strict_prepared = prepare_part1_decode(&fixture, &region_options).unwrap();
        let selected_options = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![2]),
            ..region_options.clone()
        };
        let selected_prepared = prepare_part1_decode(&fixture, &selected_options).unwrap();
        let (full_buffers, full_work) = execute(&full_prepared);
        let (strict_buffers, strict_work) = execute(&strict_prepared);
        let (selected_buffers, selected_work) = execute(&selected_prepared);
        assert_eq!(full_buffers, planar_bytes(&full));
        assert_eq!(strict_buffers, planar_bytes(&strict));
        assert_eq!(selected_buffers, planar_bytes(&strict)[2..3]);
        assert!(strict_work.executed_code_blocks < full_work.executed_code_blocks);
        assert!(strict_work.output_samples < full_work.output_samples);
        assert!(selected_work.executed_code_blocks < strict_work.executed_code_blocks);
        assert!(selected_work.output_samples < strict_work.output_samples);
        assert!(full_work.packet_body_bytes_skipped > 0);
        assert!(strict_work.packet_body_bytes_skipped > full_work.packet_body_bytes_skipped);
        assert!(selected_work.packet_body_bytes_skipped > strict_work.packet_body_bytes_skipped);
        assert_eq!(full_work.full_output_allocation_bytes, 0);
        assert_eq!(strict_work.full_output_allocation_bytes, 0);
        assert_eq!(selected_work.full_output_allocation_bytes, 0);

        let source = codestream::source::SliceSource::new(&fixture);
        let components = [0_u16, 1, 2];
        let source_prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &components,
                region: codestream::TileRegionRequest {
                    x: region.x,
                    y: region.y,
                    width: region.width,
                    height: region.height,
                },
                discard_levels: 1,
                max_layers: Some(1),
            },
        )
        .unwrap();
        let (source_buffers, source_work) = execute(&source_prepared);
        assert_eq!(source_buffers, planar_bytes(&strict));
        assert_eq!(source_work.full_output_allocation_bytes, 0);

        for max_quality_layers in [Some(1), Some(2)] {
            let limited = decode_partial(
                &fixture,
                &PartialDecodeOptions {
                    max_quality_layers,
                    ..region_options.clone()
                },
            )
            .unwrap();
            assert_eq!(limited, strict);
        }
    }

    #[test]
    fn two_level_reduced_subsampled_geometry_routes_and_selective_work_are_consistent() {
        let fixture = two_level_reduced_subsampled_fixture(257, 131);
        let reduced = ResolutionLevel::Reduced { discard_levels: 2 };
        let full_options = PartialDecodeOptions {
            resolution: reduced,
            ..PartialDecodeOptions::default()
        };
        let full = decode_partial(&fixture, &full_options).unwrap();
        assert_eq!((full.info.width, full.info.height), (65, 33));
        assert_eq!(
            full.component_info
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(0), 0, 0, 65, 33, 1, 1),
                (Some(1), 0, 0, 33, 33, 2, 1),
                (Some(2), 0, 0, 33, 17, 2, 2),
            ]
        );

        let region = Region {
            x: 64,
            y: 32,
            width: 128,
            height: 64,
        };
        let region_options = PartialDecodeOptions {
            region: Some(region),
            resolution: reduced,
            ..PartialDecodeOptions::default()
        };
        let strict = decode_partial(&fixture, &region_options).unwrap();
        assert_eq!((strict.info.width, strict.info.height), (32, 16));
        assert_eq!(
            strict
                .component_info
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(0), 16, 8, 32, 16, 1, 1),
                (Some(1), 8, 8, 16, 16, 2, 1),
                (Some(2), 8, 4, 16, 8, 2, 2),
            ]
        );
        let work_plan = plan_partial_decode_work(&fixture, &region_options).unwrap();
        assert!(!work_plan.full_image_full_resolution_fallback);
        assert_eq!(work_plan.selected_resolution.discard_levels, 2);
        assert_eq!(
            (
                work_plan.selected_resolution.width,
                work_plan.selected_resolution.height,
            ),
            (32, 16)
        );

        let assert_matches_full_crop = |cropped: &Image| {
            for ((cropped_plane, cropped_info), (full_plane, full_info)) in planar_bytes(cropped)
                .iter()
                .zip(&cropped.component_info)
                .zip(planar_bytes(&full).iter().zip(&full.component_info))
            {
                let x = usize::try_from(cropped_info.x_origin - full_info.x_origin).unwrap();
                let y = usize::try_from(cropped_info.y_origin - full_info.y_origin).unwrap();
                let width = usize::try_from(cropped_info.width).unwrap();
                let full_width = usize::try_from(full_info.width).unwrap();
                let expected = (0..usize::try_from(cropped_info.height).unwrap())
                    .flat_map(|row| {
                        let start = (y + row) * full_width + x;
                        full_plane[start..start + width].iter().copied()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(cropped_plane, &expected);
            }
        };
        assert_matches_full_crop(&strict);

        let odd = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 1,
                    y: 1,
                    width: 30,
                    height: 30,
                }),
                resolution: reduced,
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!((odd.info.width, odd.info.height), (7, 7));
        assert_eq!(
            odd.component_info
                .iter()
                .map(|component| (
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                ))
                .collect::<Vec<_>>(),
            vec![(1, 1, 7, 7), (1, 1, 3, 7), (1, 1, 3, 3)]
        );
        assert_matches_full_crop(&odd);

        let left = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 128,
                    height: 131,
                }),
                resolution: reduced,
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let right = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 128,
                    y: 0,
                    width: 129,
                    height: 131,
                }),
                resolution: reduced,
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        for component in 0..3 {
            let full_info = &full.component_info[component];
            let left_info = &left.component_info[component];
            let right_info = &right.component_info[component];
            assert_eq!(left_info.x_origin + left_info.width, right_info.x_origin);
            assert_eq!(left_info.width + right_info.width, full_info.width);
            let left_width = usize::try_from(left_info.width).unwrap();
            let right_width = usize::try_from(right_info.width).unwrap();
            let stitched = (0..usize::try_from(full_info.height).unwrap())
                .flat_map(|row| {
                    planar_bytes(&left)[component][row * left_width..(row + 1) * left_width]
                        .iter()
                        .chain(
                            &planar_bytes(&right)[component]
                                [row * right_width..(row + 1) * right_width],
                        )
                        .copied()
                })
                .collect::<Vec<_>>();
            assert_eq!(stitched, planar_bytes(&full)[component]);
        }

        let descriptors = strict.component_info.clone();
        let mut padded = descriptors
            .iter()
            .map(|component| {
                vec![0xa5; usize::try_from((component.width + 7) * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut planes = padded
                .iter_mut()
                .zip(&descriptors)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width + 7).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &strict.info,
                planes: &mut planes,
            };
            decode_partial_into(&fixture, &mut target, &region_options).unwrap();
        }
        for ((buffer, descriptor), expected) in
            padded.iter().zip(&descriptors).zip(planar_bytes(&strict))
        {
            let width = usize::try_from(descriptor.width).unwrap();
            let stride = width + 7;
            let actual = buffer
                .chunks_exact(stride)
                .flat_map(|row| row[..width].iter().copied())
                .collect::<Vec<_>>();
            assert_eq!(&actual, expected);
            assert!(
                buffer
                    .chunks_exact(stride)
                    .all(|row| row[width..].iter().all(|sample| *sample == 0xa5))
            );
        }

        let execute = |prepared: &PreparedPart1Decode<'_>| {
            let mut buffers = prepared
                .component_info()
                .iter()
                .map(|component| {
                    vec![0_u8; usize::try_from(component.width * component.height).unwrap()]
                })
                .collect::<Vec<_>>();
            let work = {
                let mut planes = buffers
                    .iter_mut()
                    .zip(prepared.component_info())
                    .map(|(samples, component)| {
                        PlaneMut::new(
                            samples,
                            component.width,
                            component.height,
                            usize::try_from(component.width).unwrap(),
                            component.sample_format,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>();
                let mut target = ImageViewMut::Planar {
                    info: prepared.info(),
                    planes: &mut planes,
                };
                execute_prepared_part1_decode_into_with_workspace(
                    prepared,
                    &mut target,
                    &mut Part1DecodeWorkspace::new(),
                    codestream::PreparedPart1ExecutionOptions {
                        instrumentation: codestream::DecodeInstrumentation::WorkCounters,
                        parallelism: codestream::DecodeExecutionParallelism::Serial,
                        ..codestream::PreparedPart1ExecutionOptions::default()
                    },
                )
                .unwrap()
            };
            (buffers, work)
        };
        let full_prepared = prepare_part1_decode(&fixture, &full_options).unwrap();
        let strict_prepared = prepare_part1_decode(&fixture, &region_options).unwrap();
        let selected_options = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![2]),
            ..region_options.clone()
        };
        let selected_prepared = prepare_part1_decode(&fixture, &selected_options).unwrap();
        let (full_buffers, full_work) = execute(&full_prepared);
        let (strict_buffers, strict_work) = execute(&strict_prepared);
        let (selected_buffers, selected_work) = execute(&selected_prepared);
        assert_eq!(full_buffers, planar_bytes(&full));
        assert_eq!(strict_buffers, planar_bytes(&strict));
        assert_eq!(selected_buffers, planar_bytes(&strict)[2..3]);
        assert!(strict_work.executed_code_blocks < full_work.executed_code_blocks);
        assert!(strict_work.output_samples < full_work.output_samples);
        assert!(selected_work.executed_code_blocks < strict_work.executed_code_blocks);
        assert!(selected_work.output_samples < strict_work.output_samples);
        assert!(full_work.packet_body_bytes_skipped > 0);
        assert!(strict_work.packet_body_bytes_skipped > 0);
        assert!(selected_work.packet_body_bytes_skipped > 0);
        assert_eq!(full_work.full_output_allocation_bytes, 0);
        assert_eq!(strict_work.full_output_allocation_bytes, 0);
        assert_eq!(selected_work.full_output_allocation_bytes, 0);

        let source = codestream::source::SliceSource::new(&fixture);
        let components = [0_u16, 1, 2];
        let source_prepared = prepare_part1_decode_from_source(
            &source,
            codestream::Part1ComponentDecodeRequest {
                component_indices: &components,
                region: codestream::TileRegionRequest {
                    x: region.x,
                    y: region.y,
                    width: region.width,
                    height: region.height,
                },
                discard_levels: 2,
                max_layers: Some(1),
            },
        )
        .unwrap();
        let (source_buffers, source_work) = execute(&source_prepared);
        assert_eq!(source_buffers, planar_bytes(&strict));
        assert_eq!(source_work.full_output_allocation_bytes, 0);

        for max_quality_layers in [Some(1), Some(2)] {
            let limited = decode_partial(
                &fixture,
                &PartialDecodeOptions {
                    max_quality_layers,
                    ..region_options.clone()
                },
            )
            .unwrap();
            assert_eq!(limited, strict);
        }
    }

    #[test]
    fn two_level_reduced_subsampled_exclusions_fail_before_caller_mutation() {
        let fixture = two_level_reduced_subsampled_fixture(129, 67);
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 32,
                y: 16,
                width: 64,
                height: 32,
            }),
            resolution: ResolutionLevel::Reduced { discard_levels: 2 },
            ..PartialDecodeOptions::default()
        };
        let info = decode_partial_info(&fixture, &options).unwrap();
        let descriptors = decode_partial_component_info(&fixture, &options).unwrap();
        let assert_rejected_without_mutation =
            |label: &str, input: &[u8], rejected_options: &PartialDecodeOptions| {
                let mut buffers = descriptors
                    .iter()
                    .map(|component| {
                        vec![0x6d; usize::try_from(component.width * component.height).unwrap()]
                    })
                    .collect::<Vec<_>>();
                {
                    let mut planes = buffers
                        .iter_mut()
                        .zip(&descriptors)
                        .map(|(samples, component)| {
                            PlaneMut::new(
                                samples,
                                component.width,
                                component.height,
                                usize::try_from(component.width).unwrap(),
                                component.sample_format,
                            )
                            .unwrap()
                        })
                        .collect::<Vec<_>>();
                    let mut target = ImageViewMut::Planar {
                        info: &info,
                        planes: &mut planes,
                    };
                    assert!(
                        decode_partial_into(input, &mut target, rejected_options).is_err(),
                        "{label} was unexpectedly admitted"
                    );
                }
                assert!(buffers.iter().flatten().all(|sample| *sample == 0x6d));
            };

        let mut malformed = fixture.clone();
        let sot = malformed
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x90])
            .unwrap();
        let psot = u32::from_be_bytes(malformed[sot + 6..sot + 10].try_into().unwrap());
        malformed[sot + 6..sot + 10].copy_from_slice(&(psot + 32).to_be_bytes());
        assert_rejected_without_mutation("malformed Psot", &malformed, &options);

        let one_decomposition = reduced_subsampled_fixture(129, 67);
        assert_rejected_without_mutation("one decomposition", &one_decomposition, &options);
        let selected_component = [0_u16];
        let source_request = |discard_levels| codestream::Part1ComponentDecodeRequest {
            component_indices: &selected_component,
            region: codestream::TileRegionRequest {
                x: 32,
                y: 16,
                width: 64,
                height: 32,
            },
            discard_levels,
            max_layers: None,
        };
        assert!(
            prepare_part1_decode_from_source(
                &codestream::source::SliceSource::new(&one_decomposition),
                source_request(2),
            )
            .is_err()
        );
        assert!(
            prepare_part1_decode_from_source(
                &codestream::source::SliceSource::new(&fixture),
                source_request(3),
            )
            .is_err()
        );

        let interleaved_info = ImageInfo::new(
            info.width,
            info.height,
            info.components,
            info.sample_format,
            info.color_model,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let interleaved_stride = usize::try_from(info.width * u32::from(info.components)).unwrap();
        let mut interleaved_samples =
            vec![0x6d; interleaved_stride * usize::try_from(info.height).unwrap()];
        {
            let mut target = ImageViewMut::Interleaved {
                info: &interleaved_info,
                samples: &mut interleaved_samples,
                stride_bytes: interleaved_stride,
            };
            assert!(decode_partial_into(&fixture, &mut target, &options).is_err());
        }
        assert!(interleaved_samples.iter().all(|sample| *sample == 0x6d));

        for (label, excluded) in [
            (
                "discard three",
                PartialDecodeOptions {
                    resolution: ResolutionLevel::Reduced { discard_levels: 3 },
                    ..options.clone()
                },
            ),
            (
                "tile request",
                PartialDecodeOptions {
                    tile: Some(TileSelection {
                        tile_x: 0,
                        tile_y: 0,
                    }),
                    region: None,
                    ..options.clone()
                },
            ),
            (
                "zero layers",
                PartialDecodeOptions {
                    max_quality_layers: Some(0),
                    ..options.clone()
                },
            ),
            (
                "empty reduced output",
                PartialDecodeOptions {
                    region: Some(Region {
                        x: 1,
                        y: 0,
                        width: 1,
                        height: 1,
                    }),
                    components: ComponentSelection::Indices(vec![0]),
                    ..options.clone()
                },
            ),
            (
                "out-of-bounds region",
                PartialDecodeOptions {
                    region: Some(Region {
                        x: 128,
                        y: 0,
                        width: 2,
                        height: 1,
                    }),
                    ..options.clone()
                },
            ),
            (
                "empty selection",
                PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![]),
                    ..options.clone()
                },
            ),
            (
                "out-of-range selection",
                PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![3]),
                    ..options.clone()
                },
            ),
            (
                "duplicate selection",
                PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![0, 0]),
                    ..options.clone()
                },
            ),
        ] {
            assert_rejected_without_mutation(label, &fixture, &excluded);
        }

        let cod = fixture
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x52])
            .unwrap();
        let siz = fixture
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x51])
            .unwrap();
        let mut mutations = Vec::new();
        let mut irreversible = fixture.clone();
        irreversible[cod + 13] = 0;
        mutations.push(("9/7", irreversible));
        let mut mct = fixture.clone();
        mct[cod + 8] = 1;
        mutations.push(("MCT", mct));
        let mut precinct = fixture.clone();
        precinct[cod + 4] = 1;
        mutations.push(("explicit precinct", precinct));
        // A non-zero image origin leaves this profile but stays a general Part 1
        // input, so caller-owned planes now agree with the owned general route.
        let mut image_origin = fixture.clone();
        image_origin[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        let origin_image = decode_partial(&image_origin, &options).unwrap();
        assert_eq!(
            super::general_part1_tests::decode_partial_into_data(
                &image_origin,
                &options,
                &origin_image,
            ),
            origin_image.data
        );
        let mut tile_origin = fixture.clone();
        tile_origin[siz + 30..siz + 34].copy_from_slice(&1_u32.to_be_bytes());
        mutations.push(("tile origin", tile_origin));
        let mut multiple_tiles = fixture.clone();
        multiple_tiles[siz + 22..siz + 26].copy_from_slice(&64_u32.to_be_bytes());
        mutations.push(("multiple tiles", multiple_tiles));
        for (label, mutation) in mutations {
            assert_rejected_without_mutation(label, &mutation, &options);
            assert!(
                prepare_part1_decode_from_source(
                    &codestream::source::SliceSource::new(&mutation),
                    source_request(2),
                )
                .is_err(),
                "source-backed {label} mutation was unexpectedly admitted"
            );
        }
    }

    #[test]
    fn reduced_subsampled_rejections_and_malformed_preflight_fail_closed() {
        let fixture = reduced_subsampled_fixture(129, 67);
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 32,
                y: 16,
                width: 64,
                height: 32,
            }),
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..PartialDecodeOptions::default()
        };
        let info = decode_partial_info(&fixture, &options).unwrap();
        let descriptors = decode_partial_component_info(&fixture, &options).unwrap();

        let mut malformed = fixture.clone();
        let sot = malformed
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x90])
            .unwrap();
        let psot = u32::from_be_bytes(malformed[sot + 6..sot + 10].try_into().unwrap());
        malformed[sot + 6..sot + 10].copy_from_slice(&(psot + 32).to_be_bytes());
        let mut buffers = descriptors
            .iter()
            .map(|component| {
                vec![0x6d; usize::try_from(component.width * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut planes = buffers
                .iter_mut()
                .zip(&descriptors)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&malformed, &mut target, &options).is_err());
        }
        assert!(buffers.iter().flatten().all(|sample| *sample == 0x6d));

        for excluded in [
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 2 },
                ..options.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..options.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(0),
                ..options.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 1,
                    y: 0,
                    width: 1,
                    height: 1,
                }),
                components: ComponentSelection::Indices(vec![0]),
                ..options.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    x: 128,
                    y: 0,
                    width: 2,
                    height: 1,
                }),
                ..options.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![]),
                ..options.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![3]),
                ..options.clone()
            },
        ] {
            assert!(decode_partial(&fixture, &excluded).is_err());
        }
        // The native routes refuse a tile request; the general Part 1 path
        // serves it.
        let tile = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 0,
                tile_y: 0,
            }),
            region: None,
            ..options.clone()
        };
        assert!(prepare_part1_decode(&fixture, &tile).is_err());
        assert!(super::general_part1_tests::refused_or_served_by_general_part1(&fixture, &tile));

        let cod = fixture
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x52])
            .unwrap();
        let siz = fixture
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x51])
            .unwrap();
        let mut mutations = Vec::new();
        let mut irreversible = fixture.clone();
        irreversible[cod + 13] = 0;
        mutations.push(irreversible);
        let mut mct = fixture.clone();
        mct[cod + 8] = 1;
        mutations.push(mct);
        let mut precinct = fixture.clone();
        precinct[cod + 4] = 1;
        mutations.push(precinct);
        let mut non_zero_origin = fixture.clone();
        non_zero_origin[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        mutations.push(non_zero_origin);
        let mut second_tile = fixture.clone();
        second_tile[siz + 22..siz + 26].copy_from_slice(&64_u32.to_be_bytes());
        mutations.push(second_tile);
        // The native routes refuse these; the general Part 1 path serves
        // those that it admits.
        for mutation in mutations {
            assert!(prepare_part1_decode(&mutation, &options).is_err());
            super::general_part1_tests::refused_or_served_by_general_part1(&mutation, &options);
        }
    }

    #[test]
    fn source_backed_discard_classifies_complete_sampling_before_selection() {
        let width = 129_u32;
        let height = 67_u32;
        let sampling = [(1_u8, 1_u8), (2, 2)];
        let planes = sampling
            .iter()
            .enumerate()
            .map(|(component, (horizontal, vertical))| {
                let native_width = width.div_ceil(u32::from(*horizontal));
                let native_height = height.div_ceil(u32::from(*vertical));
                (0..native_width * native_height)
                    .map(|sample| ((sample * (19 + component as u32 * 12) + 23) % 251) as u8)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let components = planes
            .iter()
            .zip(sampling)
            .map(|(samples, (horizontal_separation, vertical_separation))| {
                codestream::SubsampledU8TestComponent {
                    horizontal_separation,
                    vertical_separation,
                    samples,
                }
            })
            .collect::<Vec<_>>();
        let mixed = codestream::encode_planar_u8_subsampled_two_decomp_test_fixture(
            width,
            height,
            &components,
        )
        .unwrap();
        let mixed_source = codestream::source::SliceSource::new(&mixed);
        let selected_unit_component = [0_u16];
        let request = codestream::Part1ComponentDecodeRequest {
            component_indices: &selected_unit_component,
            region: codestream::TileRegionRequest {
                x: 0,
                y: 0,
                width,
                height,
            },
            discard_levels: 2,
            max_layers: None,
        };
        let mixed_prepared = prepare_part1_decode_from_source(&mixed_source, request).unwrap();
        assert_eq!(
            (
                mixed_prepared.component_info()[0].width,
                mixed_prepared.component_info()[0].height,
                mixed_prepared.component_info()[0].horizontal_separation,
                mixed_prepared.component_info()[0].vertical_separation,
            ),
            (33, 17, 1, 1)
        );

        let unit_samples = (0..width * height)
            .map(|sample| ((sample * 29 + 11) % 251) as u8)
            .collect::<Vec<_>>();
        let unit = codestream::encode_grayscale_u8_two_decomp(codestream::GrayscaleU8Encode {
            width,
            height,
            samples: &unit_samples,
            stride_bytes: usize::try_from(width).unwrap(),
        })
        .unwrap();
        let unit_source = codestream::source::SliceSource::new(&unit);
        let prepared = prepare_part1_decode_from_source(&unit_source, request).unwrap();
        assert_eq!((prepared.info().width, prepared.info().height), (33, 17));
        assert_eq!(prepared.component_info().len(), 1);
        assert_eq!(
            (
                prepared.component_info()[0].width,
                prepared.component_info()[0].height,
                prepared.component_info()[0].horizontal_separation,
                prepared.component_info()[0].vertical_separation,
            ),
            (33, 17, 1, 1)
        );
    }

    #[test]
    fn subsampled_partial_decode_preserves_native_geometry_bytes_and_selective_work() {
        let (fixture, full_expected) = subsampled_fixture(129, 65);
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 1,
                y: 1,
                width: 31,
                height: 31,
            }),
            ..PartialDecodeOptions::default()
        };
        let info = decode_partial_info(&fixture, &options).unwrap();
        assert_eq!((info.width, info.height, info.components), (31, 31, 3));
        let descriptors = decode_partial_component_info(&fixture, &options).unwrap();
        assert_eq!(
            descriptors
                .iter()
                .map(|component| (
                    component.source_component,
                    component.x_origin,
                    component.y_origin,
                    component.width,
                    component.height,
                    component.horizontal_separation,
                    component.vertical_separation,
                ))
                .collect::<Vec<_>>(),
            vec![
                (Some(0), 1, 1, 31, 31, 1, 1),
                (Some(1), 1, 1, 15, 31, 2, 1),
                (Some(2), 1, 1, 15, 15, 2, 2),
            ]
        );

        let owned = decode_partial(&fixture, &options).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(owned.component_info, descriptors);
        let owned_planes = planar_bytes(&owned);
        for (plane, descriptor) in owned_planes.iter().zip(&descriptors) {
            let source = &full_expected[usize::from(descriptor.source_component.unwrap())];
            let full_width = 129_u32.div_ceil(u32::from(descriptor.horizontal_separation));
            let expected = (descriptor.y_origin..descriptor.y_origin + descriptor.height)
                .flat_map(|y| {
                    let start = usize::try_from(y * full_width + descriptor.x_origin).unwrap();
                    source[start..start + usize::try_from(descriptor.width).unwrap()]
                        .iter()
                        .copied()
                })
                .collect::<Vec<_>>();
            assert_eq!(plane, &expected);
        }

        let mut caller_buffers = descriptors
            .iter()
            .map(|component| {
                vec![0xa5; usize::try_from(component.width * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut caller_planes = caller_buffers
                .iter_mut()
                .zip(&descriptors)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut caller_planes,
            };
            decode_partial_into(&fixture, &mut target, &options).unwrap();
        }
        assert_eq!(caller_buffers, owned_planes);

        let one_options = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![2]),
            ..options.clone()
        };
        let one = decode_partial(&fixture, &one_options).unwrap();
        assert_eq!(one.component_info, vec![descriptors[2].clone()]);
        assert_eq!(planar_bytes(&one), &owned_planes[2..3]);

        let all_prepared = prepare_part1_decode(&fixture, &options).unwrap();
        let one_prepared = prepare_part1_decode(&fixture, &one_options).unwrap();
        let execute = |prepared: &PreparedPart1Decode<'_>| {
            let mut buffers = prepared
                .component_info()
                .iter()
                .map(|component| {
                    vec![0_u8; usize::try_from(component.width * component.height).unwrap()]
                })
                .collect::<Vec<_>>();
            let timings = {
                let mut planes = buffers
                    .iter_mut()
                    .zip(prepared.component_info())
                    .map(|(samples, component)| {
                        PlaneMut::new(
                            samples,
                            component.width,
                            component.height,
                            usize::try_from(component.width).unwrap(),
                            component.sample_format,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>();
                let mut target = ImageViewMut::Planar {
                    info: prepared.info(),
                    planes: &mut planes,
                };
                execute_prepared_part1_decode_into_with_workspace(
                    prepared,
                    &mut target,
                    &mut Part1DecodeWorkspace::new(),
                    codestream::PreparedPart1ExecutionOptions {
                        instrumentation: codestream::DecodeInstrumentation::WorkCounters,
                        parallelism: codestream::DecodeExecutionParallelism::Serial,
                        ..codestream::PreparedPart1ExecutionOptions::default()
                    },
                )
                .unwrap()
            };
            (buffers, timings)
        };
        let (all_buffers, all_work) = execute(&all_prepared);
        let (one_buffers, one_work) = execute(&one_prepared);
        assert_eq!(all_buffers, owned_planes);
        assert_eq!(one_buffers, &owned_planes[2..3]);
        assert!(one_work.executed_code_blocks < all_work.executed_code_blocks);
        assert!(one_work.output_samples < all_work.output_samples);
        assert!(all_work.packet_body_bytes_skipped > 0);
        assert!(one_work.packet_body_bytes_skipped > all_work.packet_body_bytes_skipped);

        let limited = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                max_quality_layers: Some(1),
                ..options
            },
        )
        .unwrap();
        assert_eq!(planar_bytes(&limited), owned_planes);
    }

    #[test]
    fn subsampled_partial_partitions_stitch_on_native_boundaries() {
        let (fixture, expected) = subsampled_fixture(129, 65);
        let full = decode_partial(&fixture, &PartialDecodeOptions::default()).unwrap();
        assert_eq!(planar_bytes(&full), expected.as_slice());

        let left = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 65,
                }),
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let right = decode_partial(
            &fixture,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 64,
                    y: 0,
                    width: 65,
                    height: 65,
                }),
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let left_planes = planar_bytes(&left);
        let right_planes = planar_bytes(&right);
        for component in 0..3 {
            let full_info = &full.component_info[component];
            let left_info = &left.component_info[component];
            let right_info = &right.component_info[component];
            assert_eq!(left_info.height, full_info.height);
            assert_eq!(right_info.height, full_info.height);
            assert_eq!(left_info.width + right_info.width, full_info.width);
            assert_eq!(left_info.x_origin + left_info.width, right_info.x_origin);
            let stitched = (0..usize::try_from(full_info.height).unwrap())
                .flat_map(|row| {
                    let left_width = usize::try_from(left_info.width).unwrap();
                    let right_width = usize::try_from(right_info.width).unwrap();
                    left_planes[component][row * left_width..(row + 1) * left_width]
                        .iter()
                        .chain(&right_planes[component][row * right_width..(row + 1) * right_width])
                        .copied()
                })
                .collect::<Vec<_>>();
            assert_eq!(stitched, expected[component]);
        }
    }

    #[test]
    fn subsampled_partial_preflight_is_transactional_and_exclusions_fail_closed() {
        let (fixture, _) = subsampled_fixture(129, 65);
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 1,
                y: 1,
                width: 31,
                height: 31,
            }),
            ..PartialDecodeOptions::default()
        };
        let info = decode_partial_info(&fixture, &options).unwrap();
        let descriptors = decode_partial_component_info(&fixture, &options).unwrap();
        let mut malformed = fixture.clone();
        let sot = malformed
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x90])
            .unwrap();
        let psot = u32::from_be_bytes(malformed[sot + 6..sot + 10].try_into().unwrap());
        malformed[sot + 6..sot + 10].copy_from_slice(&(psot + 32).to_be_bytes());
        let mut buffers = descriptors
            .iter()
            .map(|component| {
                vec![0x6d; usize::try_from(component.width * component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut planes = buffers
                .iter_mut()
                .zip(&descriptors)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width).unwrap(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&malformed, &mut target, &options).is_err());
        }
        assert!(buffers.iter().flatten().all(|sample| *sample == 0x6d));

        let empty_native = PartialDecodeOptions {
            region: Some(Region {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            }),
            components: ComponentSelection::Indices(vec![1]),
            ..PartialDecodeOptions::default()
        };
        assert!(matches!(
            decode_partial_component_info(&fixture, &empty_native),
            Err(J2kError::InvalidParameter {
                parameter: "region",
                ..
            })
        ));

        for excluded in [
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..options.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..options.clone()
            },
        ] {
            assert!(decode_partial(&fixture, &excluded).is_err());
        }
        // The native routes refuse a tile request; the general Part 1 path
        // serves it.
        let tile = PartialDecodeOptions {
            tile: Some(TileSelection {
                tile_x: 0,
                tile_y: 0,
            }),
            region: None,
            ..options.clone()
        };
        assert!(prepare_part1_decode(&fixture, &tile).is_err());
        assert!(super::general_part1_tests::refused_or_served_by_general_part1(&fixture, &tile));

        let mut irreversible = fixture.clone();
        let cod = irreversible
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x52])
            .unwrap();
        irreversible[cod + 13] = 0;
        assert!(!is_direct_selective_part1_component_profile(&irreversible));
        assert!(prepare_part1_decode(&irreversible, &options).is_err());
        super::general_part1_tests::refused_or_served_by_general_part1(&irreversible, &options);

        let mut non_zero_origin = fixture;
        let siz = non_zero_origin
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x51])
            .unwrap();
        non_zero_origin[siz + 6..siz + 10].copy_from_slice(&130_u32.to_be_bytes());
        non_zero_origin[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        non_zero_origin[siz + 30..siz + 34].copy_from_slice(&1_u32.to_be_bytes());
        assert!(prepare_part1_decode(&non_zero_origin, &options).is_err());
        super::general_part1_tests::refused_or_served_by_general_part1(&non_zero_origin, &options);
    }

    fn insert_main_coc(codestream: Vec<u8>, parameters: [u8; 5]) -> Vec<u8> {
        insert_main_coc_with_scoc(codestream, 0, &parameters)
    }

    fn insert_main_coc_with_scoc(mut codestream: Vec<u8>, scoc: u8, parameters: &[u8]) -> Vec<u8> {
        let sot = codestream
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x90])
            .unwrap();
        let lcoc = u16::try_from(parameters.len() + 4).unwrap();
        let mut coc = vec![0xff, 0x53];
        coc.extend_from_slice(&lcoc.to_be_bytes());
        coc.extend_from_slice(&[0, scoc]);
        coc.extend_from_slice(parameters);
        codestream.splice(sot..sot, coc);
        codestream
    }

    #[test]
    fn component_info_retains_checked_absolute_native_geometry() {
        let samples = (0_u8..16).collect::<Vec<_>>();
        let mut fixture =
            codestream::encode_planar_u8_no_decomp_test_fixture(4, 4, &[&samples, &samples])
                .unwrap();
        let siz = fixture
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x51])
            .unwrap();
        fixture[siz + 6..siz + 10].copy_from_slice(&20_u32.to_be_bytes());
        fixture[siz + 10..siz + 14].copy_from_slice(&18_u32.to_be_bytes());
        fixture[siz + 14..siz + 18].copy_from_slice(&3_u32.to_be_bytes());
        fixture[siz + 18..siz + 22].copy_from_slice(&5_u32.to_be_bytes());
        fixture[siz + 22..siz + 26].copy_from_slice(&20_u32.to_be_bytes());
        fixture[siz + 26..siz + 30].copy_from_slice(&18_u32.to_be_bytes());
        fixture[siz + 30..siz + 34].copy_from_slice(&1_u32.to_be_bytes());
        fixture[siz + 34..siz + 38].copy_from_slice(&2_u32.to_be_bytes());
        fixture[siz + 43] = 0x80 | 10;
        fixture[siz + 44] = 2;
        fixture[siz + 45] = 3;

        let info = part1_component_info_at_resolution(
            &fixture,
            &ComponentSelection::All,
            Some(Region {
                x: 2,
                y: 1,
                width: 9,
                height: 8,
            }),
            1,
        )
        .unwrap();

        assert_eq!(
            info[0],
            ComponentInfo {
                source_component: Some(0),
                width: 4,
                height: 4,
                x_origin: 3,
                y_origin: 3,
                horizontal_separation: 1,
                vertical_separation: 1,
                sample_format: SampleFormat::U8,
            }
        );
        assert_eq!(
            info[1],
            ComponentInfo {
                source_component: Some(1),
                width: 2,
                height: 2,
                x_origin: 2,
                y_origin: 1,
                horizontal_separation: 2,
                vertical_separation: 3,
                sample_format: SampleFormat::with_byte_order(11, true, Some(SampleEndian::Little),)
                    .unwrap(),
            }
        );

        let parsed = codestream::parse(&fixture).unwrap();
        let plan = codestream::plan_tile_region_decode(
            &parsed,
            codestream::TileRegionRequest {
                x: 2,
                y: 1,
                width: 9,
                height: 8,
            },
        )
        .unwrap();
        assert_eq!(plan.tiles.len(), 1);
        assert_eq!(plan.tiles[0].tile.x, 0);
        assert_eq!(plan.tiles[0].tile.y, 0);
        assert_eq!(plan.tiles[0].intersection, plan.request);
    }

    #[test]
    fn reduced_partial_decode_uses_coc_decomposition_over_cod() {
        let samples = (0..64 * 64)
            .map(|sample| ((sample * 17 + sample / 64) & 0xff) as u8)
            .collect::<Vec<_>>();
        let mut codestream =
            codestream::encode_grayscale_u8_one_decomp(codestream::GrayscaleU8Encode {
                width: 64,
                height: 64,
                samples: &samples,
                stride_bytes: 64,
            })
            .unwrap();
        let original = codestream::parse(&codestream)
            .unwrap()
            .coding_style
            .unwrap();
        let transform = match original.transform {
            codestream::WaveletTransform::Irreversible97 => 0,
            codestream::WaveletTransform::Reversible53 => 1,
        };
        let parameters = [
            original.decomposition_levels,
            original.code_block_width_exponent - 2,
            original.code_block_height_exponent - 2,
            original.code_block_style,
            transform,
        ];
        let cod = codestream
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x52])
            .unwrap();
        codestream[cod + 9] = 0;
        let codestream = insert_main_coc(codestream, parameters);

        let parsed = codestream::parse(&codestream).unwrap();
        assert_eq!(parsed.coding_style.unwrap().decomposition_levels, 0);
        assert_eq!(
            parsed
                .uniform_effective_coding_style()
                .unwrap()
                .decomposition_levels,
            1
        );

        let decoded = decode_partial(
            &codestream,
            &PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(decoded.info.width, 32);
        assert_eq!(decoded.info.height, 32);
    }

    #[test]
    fn odd_origin_reduced_region_matches_info_owned_caller_and_stitch_paths() {
        let samples = (0..64 * 64)
            .map(|sample| ((sample * 29 + sample / 64 * 7) & 0xff) as u8)
            .collect::<Vec<_>>();
        let codestream =
            codestream::encode_grayscale_u8_one_decomp(codestream::GrayscaleU8Encode {
                width: 64,
                height: 64,
                samples: &samples,
                stride_bytes: 64,
            })
            .unwrap();
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 1,
                y: 3,
                width: 15,
                height: 13,
            }),
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..PartialDecodeOptions::default()
        };

        let info = decode_partial_info(&codestream, &options).unwrap();
        assert_eq!((info.width, info.height), (7, 6));
        let owned = decode_partial(&codestream, &options).unwrap();
        assert_eq!(owned.info, info);
        assert_eq!(
            owned.component_info[0],
            ComponentInfo {
                source_component: Some(0),
                width: 7,
                height: 6,
                x_origin: 1,
                y_origin: 2,
                horizontal_separation: 1,
                vertical_separation: 1,
                sample_format: SampleFormat::U8,
            }
        );
        let ImageData::Planes(owned_planes) = &owned.data else {
            panic!("planar partial decode returned interleaved data");
        };
        let owned_plane = &owned_planes[0];

        let mut caller_samples = vec![0xa5; usize::try_from(info.width * info.height).unwrap()];
        let mut caller_planes = [PlaneMut::new(
            &mut caller_samples,
            info.width,
            info.height,
            usize::try_from(info.width).unwrap(),
            info.sample_format,
        )
        .unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut caller_planes,
        };
        decode_partial_into(&codestream, &mut target, &options).unwrap();
        assert_eq!(&caller_samples, owned_plane);

        let full = decode_partial(
            &codestream,
            &PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let ImageData::Planes(full_planes) = full.data else {
            panic!("planar full reduced decode returned interleaved data");
        };
        let expected_from_full = (2_usize..8)
            .flat_map(|y| {
                let row = &full_planes[0][y * 32..(y + 1) * 32];
                row[1..8].iter().copied()
            })
            .collect::<Vec<_>>();
        assert_eq!(owned_plane, &expected_from_full);

        let left = decode_partial(
            &codestream,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 1,
                    y: 3,
                    width: 7,
                    height: 13,
                }),
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        let right = decode_partial(
            &codestream,
            &PartialDecodeOptions {
                region: Some(Region {
                    x: 8,
                    y: 3,
                    width: 8,
                    height: 13,
                }),
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..PartialDecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!((left.info.width, right.info.width), (3, 4));
        let (ImageData::Planes(left_planes), ImageData::Planes(right_planes)) =
            (left.data, right.data)
        else {
            panic!("partitioned planar decode returned interleaved data");
        };
        let stitched = (0..6_usize)
            .flat_map(|row| {
                left_planes[0][row * 3..(row + 1) * 3]
                    .iter()
                    .chain(&right_planes[0][row * 4..(row + 1) * 4])
                    .copied()
            })
            .collect::<Vec<_>>();
        assert_eq!(stitched, *owned_plane);
    }

    #[test]
    fn inspect_classifies_structural_coc_precincts_before_decode_admission() {
        let samples = (0..16).map(|sample| sample as u8).collect::<Vec<_>>();
        let codestream =
            codestream::encode_planar_u8_no_decomp_test_fixture(4, 4, &[&samples]).unwrap();
        let codestream = insert_main_coc_with_scoc(codestream, 1, &[0, 2, 2, 0, 1, 0x11]);

        // Profile routes refuse the explicit COC precinct table. The general
        // Part 1 path admits it structurally, so inspection reports a raw
        // component decode as supported. The packets were written for one
        // default precinct, so packet decoding must still fail closed.
        assert!(!codestream::is_algorithmic_baseline_profile(&codestream));
        let metadata = inspect(&codestream, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let components = DecodeOptions::default().with_mode(DecodeMode::Components);
        assert!(decode(&codestream, &components).is_err());
        // The general presentation admits it too, and fails closed alike.
        assert!(decode(&codestream, &DecodeOptions::default()).is_err());
    }

    #[test]
    fn inspect_reports_the_complete_htj2k_lossless_admission_diagnostic() {
        let samples = (0..64)
            .map(|sample| u8::try_from((sample * 19 + 5) % 251).unwrap())
            .collect::<Vec<_>>();
        let fixture = || {
            codestream::encode_htj2k_grayscale_u8_no_decomp(codestream::GrayscaleU8Encode {
                width: 8,
                height: 8,
                samples: &samples,
                stride_bytes: 8,
            })
            .unwrap()
        };
        let multitile_fixture = |decomposition_levels: u8, declared_tile_parts: u8| {
            let mut codestream = fixture();
            if decomposition_levels != 0 {
                let cod = codestream
                    .windows(2)
                    .position(|bytes| bytes == [0xff, 0x52])
                    .unwrap();
                codestream[cod + 9] = decomposition_levels;
                let qcd = codestream
                    .windows(2)
                    .position(|bytes| bytes == [0xff, 0x5c])
                    .unwrap();
                let old_length = usize::from(u16::from_be_bytes(
                    codestream[qcd + 2..qcd + 4].try_into().unwrap(),
                ));
                let exponent = codestream[qcd + 5];
                let added = usize::from(decomposition_levels) * 3;
                codestream.splice(
                    qcd + 2 + old_length..qcd + 2 + old_length,
                    vec![exponent; added],
                );
                codestream[qcd + 2..qcd + 4]
                    .copy_from_slice(&u16::try_from(old_length + added).unwrap().to_be_bytes());
            }

            let siz = codestream
                .windows(2)
                .position(|bytes| bytes == [0xff, 0x51])
                .unwrap();
            codestream[siz + 22..siz + 26].copy_from_slice(&4_u32.to_be_bytes());
            let sot = codestream
                .windows(2)
                .position(|bytes| bytes == [0xff, 0x90])
                .unwrap();
            codestream[sot + 11] = declared_tile_parts;
            let tile_part_length = usize::try_from(u32::from_be_bytes(
                codestream[sot + 6..sot + 10].try_into().unwrap(),
            ))
            .unwrap();
            let tile_part_end = sot + tile_part_length;
            let mut second_tile = codestream[sot..tile_part_end].to_vec();
            second_tile[4..6].copy_from_slice(&1_u16.to_be_bytes());
            second_tile[11] = declared_tile_parts;
            codestream.splice(tile_part_end..tile_part_end, second_tile);
            codestream
        };

        assert_eq!(
            inspect(&fixture(), &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        );

        let mut invalid_qcd = fixture();
        let qcd = invalid_qcd
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x5c])
            .unwrap();
        invalid_qcd[qcd + 4] = 0xe0;
        invalid_qcd[qcd + 5] = 0xf8;
        assert!(matches!(
            inspect(&invalid_qcd, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::MarkerSegment,
                ref detail,
            } if detail.contains("reversible scalar QCD")
        ));

        let mut contradictory_classic_style = fixture();
        let cod = contradictory_classic_style
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x52])
            .unwrap();
        contradictory_classic_style[cod + 12] = 0;
        assert!(matches!(
            inspect(&contradictory_classic_style, &InspectOptions::default()),
            Err(J2kError::InvalidInput { ref message, .. })
                if message.contains("HT-only code-blocks")
        ));
        let decode_options = DecodeOptions::default();
        let valid_shape = decode_shape(&fixture(), &decode_options).unwrap();
        let info = valid_shape.image_info().unwrap();
        let mut invalid_samples = vec![0x6d; usize::try_from(info.width * info.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut invalid_samples,
                info.width,
                info.height,
                usize::try_from(info.width).unwrap(),
                info.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(&contradictory_classic_style, &mut target, &decode_options),
                Err(J2kError::InvalidInput { .. })
            ));
        }
        assert!(invalid_samples.iter().all(|sample| *sample == 0x6d));

        let mut broader_capability = fixture();
        let cap = broader_capability
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x50])
            .unwrap();
        broader_capability[cap + 8..cap + 10].copy_from_slice(&0x2000_u16.to_be_bytes());
        assert_eq!(
            inspect(&broader_capability, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        );
        let broader_owned = decode(&broader_capability, &decode_options).unwrap();
        assert_eq!(planar_bytes(&broader_owned)[0], samples);
        let mut broader_samples = vec![0x7b; usize::try_from(info.width * info.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut broader_samples,
                info.width,
                info.height,
                usize::try_from(info.width).unwrap(),
                info.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_into(&broader_capability, &mut target, &decode_options).unwrap();
        }
        assert_eq!(broader_samples, samples);

        let mut actual_multiple_sets =
            codestream::encode_htj2k_two_layer_multiple_set_test_fixture(false).unwrap();
        let cap = actual_multiple_sets
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x50])
            .unwrap();
        actual_multiple_sets[cap + 8..cap + 10].copy_from_slice(&0x2000_u16.to_be_bytes());
        // Every native route refuses multiple effective HT sets. The repeated
        // set places its cleanup pass one bit-plane below the sub-band's least
        // significant bit-plane (ISO/IEC 15444-15 B.3; ISO/IEC 15444-1 E.1),
        // so the general Part 1 path decodes the last set above it, here the
        // first, and the general presentation renders that component.
        assert!(matches!(
            inspect(&actual_multiple_sets, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        ));
        let general = decode(
            &actual_multiple_sets,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        // The fixture codes the ramp 0 to 63 over 8 by 8 samples.
        assert_eq!(general.data, ImageData::Planes(vec![(0_u8..64).collect()]));
        assert_general_presentation_renders(&actual_multiple_sets);

        let empty_second_singleht =
            codestream::encode_htj2k_two_layer_empty_second_set_test_fixture().unwrap();
        assert!(matches!(
            inspect(&empty_second_singleht, &InspectOptions::default()),
            Err(J2kError::InvalidInput { ref message, .. })
                if message.contains("SINGLEHT")
        ));
        let mut empty_second_multiht = empty_second_singleht;
        let cap = empty_second_multiht
            .windows(2)
            .position(|bytes| bytes == [0xff, 0x50])
            .unwrap();
        empty_second_multiht[cap + 8..cap + 10].copy_from_slice(&0x2000_u16.to_be_bytes());
        // Every native route refuses multiple HT sets. The general Part 1
        // path decodes the last set with a non-empty cleanup segment, here
        // the first (ISO/IEC 15444-15 B.3), and the general presentation
        // renders that component as greyscale.
        assert!(matches!(
            inspect(&empty_second_multiht, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        ));
        let general = decode(
            &empty_second_multiht,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        // The fixture codes the ramp 0 to 63 over 8 by 8 samples.
        assert_eq!(general.data, ImageData::Planes(vec![(0_u8..64).collect()]));
        assert_general_presentation_renders(&empty_second_multiht);
        let mut empty_second_samples =
            vec![0x4e; usize::try_from(info.width * info.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut empty_second_samples,
                info.width,
                info.height,
                usize::try_from(info.width).unwrap(),
                info.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_into(&empty_second_multiht, &mut target, &decode_options).unwrap();
        }
        assert_eq!(empty_second_samples, (0_u8..64).collect::<Vec<_>>());

        for split_across_tile_parts in [false, true] {
            let mut contradictory_sets =
                codestream::encode_htj2k_two_layer_multiple_set_test_fixture(
                    split_across_tile_parts,
                )
                .unwrap();
            let cap = contradictory_sets
                .windows(2)
                .position(|bytes| bytes == [0xff, 0x50])
                .unwrap();
            contradictory_sets[cap + 8..cap + 10].copy_from_slice(&0x1000_u16.to_be_bytes());
            assert!(matches!(
                inspect(&contradictory_sets, &InspectOptions::default()),
                Err(J2kError::InvalidInput { ref message, .. })
                    if message.contains("SINGLEHT")
            ));

            let mut contradiction_samples =
                vec![0x53; usize::try_from(info.width * info.height).unwrap()];
            {
                let plane = PlaneMut::new(
                    &mut contradiction_samples,
                    info.width,
                    info.height,
                    usize::try_from(info.width).unwrap(),
                    info.sample_format,
                )
                .unwrap();
                let mut planes = [plane];
                let mut target = ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                };
                assert!(matches!(
                    decode_into(&contradictory_sets, &mut target, &decode_options),
                    Err(J2kError::InvalidInput { ref message, .. })
                        if message.contains("SINGLEHT")
                ));
            }
            assert!(contradiction_samples.iter().all(|sample| *sample == 0x53));
        }

        let one_decomp_contradiction =
            codestream::encode_htj2k_one_decomp_two_layer_multiple_set_test_fixture().unwrap();
        assert!(matches!(
            inspect(&one_decomp_contradiction, &InspectOptions::default()),
            Err(J2kError::InvalidInput { ref message, .. })
                if message.contains("SINGLEHT")
        ));
        let mut one_decomp_samples = vec![0x39; usize::try_from(info.width * info.height).unwrap()];
        {
            let plane = PlaneMut::new(
                &mut one_decomp_samples,
                info.width,
                info.height,
                usize::try_from(info.width).unwrap(),
                info.sample_format,
            )
            .unwrap();
            let mut planes = [plane];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(matches!(
                decode_into(&one_decomp_contradiction, &mut target, &decode_options),
                Err(J2kError::InvalidInput { ref message, .. })
                    if message.contains("SINGLEHT")
            ));
        }
        assert!(one_decomp_samples.iter().all(|sample| *sample == 0x39));

        let multitile_decomposition = multitile_fixture(1, 1);
        assert!(matches!(
            support_from_codestream(
                &codestream::parse(&multitile_decomposition).unwrap(),
                Some(&multitile_decomposition),
                false
            ),
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::WaveletTransform,
                ref detail,
            } if detail.contains("multi-tile HTJ2K lossless decode requires zero decomposition")
        ));
        // The general Part 1 path admits the edited headers, then refuses the
        // data, which was coded for zero decomposition levels.
        let components = DecodeOptions {
            mode: DecodeMode::Components,
            ..DecodeOptions::default()
        };
        assert!(matches!(
            inspect(&multitile_decomposition, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        ));
        assert!(matches!(
            decode(&multitile_decomposition, &components),
            Err(J2kError::InvalidInput { .. })
        ));

        let unspecified_tile_part_count = multitile_fixture(0, 0);
        // Part 1 permits an unspecified tile-part count (A.4.2), so the
        // general Part 1 path decodes what the native route refuses.
        assert!(matches!(
            inspect(&unspecified_tile_part_count, &InspectOptions::default())
                .unwrap()
                .support,
            SupportStatus::Supported
        ));
        assert_eq!(
            decode(&unspecified_tile_part_count, &components).unwrap(),
            decode(&multitile_fixture(0, 1), &components).unwrap()
        );
        assert!(matches!(
            support_from_codestream(
                &codestream::parse(&unspecified_tile_part_count).unwrap(),
                Some(&unspecified_tile_part_count),
                false
            ),
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::MarkerSegment,
                ref detail,
            } if detail.contains("exactly one tile-part for every tile")
        ));

        let retained_payload_failure = multitile_fixture(0, 1);
        let mut parsed = codestream::parse(&retained_payload_failure).unwrap();
        parsed.tiles[0].payload_offset = Some(usize::MAX);
        assert!(matches!(
            // The native classification alone; the general Part 1 path
            // parses the bytes again when it decodes.
            support_from_codestream(&parsed, Some(&retained_payload_failure), false),
            SupportStatus::Unsupported {
                feature: UnsupportedFeature::MarkerSegment,
                ref detail,
            } if detail.contains("retained payload state")
        ));
    }

    #[test]
    fn p0_07_route_admits_only_its_exact_bounded_output_request() {
        let admitted = PartialDecodeOptions {
            region: Some(Region {
                x: 0,
                y: 0,
                width: 128,
                height: 128,
            }),
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        };
        assert!(is_p0_07_output_request(&admitted));

        let mutations = [
            PartialDecodeOptions {
                region: None,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                region: Some(Region {
                    width: 127,
                    ..admitted.region.unwrap()
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 1 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(8),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
        ];
        assert!(
            mutations
                .iter()
                .all(|request| !is_p0_07_output_request(request))
        );
    }

    #[test]
    fn p0_08_route_admits_only_its_exact_reduction_five_request() {
        let admitted = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 5 },
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        };
        assert!(is_p0_08_output_request(&admitted));

        let mutations = [
            PartialDecodeOptions {
                region: Some(Region {
                    x: 0,
                    y: 0,
                    width: 17,
                    height: 96,
                }),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 4 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                resolution: ResolutionLevel::Reduced { discard_levels: 6 },
                ..admitted.clone()
            },
            PartialDecodeOptions {
                components: ComponentSelection::All,
                ..admitted.clone()
            },
            PartialDecodeOptions {
                max_quality_layers: Some(30),
                ..admitted.clone()
            },
            PartialDecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
        ];
        assert!(
            mutations
                .iter()
                .all(|request| !is_p0_08_output_request(request))
        );
    }

    #[test]
    fn p0_10_route_admits_only_component_zero_planar_full_decode() {
        let admitted = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            ..DecodeOptions::default()
        };
        assert!(is_p0_10_decode_request(&admitted));

        let mutations = [
            DecodeOptions {
                allow_best_effort_backend_decode: true,
                ..admitted.clone()
            },
            DecodeOptions {
                mode: DecodeMode::Rendered,
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::All,
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![1]),
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![0, 1]),
                ..admitted.clone()
            },
            DecodeOptions {
                max_quality_layers: Some(2),
                ..admitted.clone()
            },
            DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
        ];
        assert!(
            mutations
                .iter()
                .all(|request| !is_p0_10_decode_request(request))
        );
    }

    #[test]
    fn p0_13_route_admits_only_component_zero_planar_full_decode() {
        let admitted = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            ..DecodeOptions::default()
        };
        assert!(is_p0_13_decode_request(&admitted));

        let mutations = [
            DecodeOptions {
                allow_best_effort_backend_decode: true,
                ..admitted.clone()
            },
            DecodeOptions {
                mode: DecodeMode::Rendered,
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::All,
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![1]),
                ..admitted.clone()
            },
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![0, 1]),
                ..admitted.clone()
            },
            DecodeOptions {
                max_quality_layers: Some(1),
                ..admitted.clone()
            },
            DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..admitted.clone()
            },
        ];
        assert!(
            mutations
                .iter()
                .all(|request| !is_p0_13_decode_request(request))
        );
    }
}

#[cfg(test)]
mod many_tile_tests {
    //! Codestreams with thousands of tiles. Per-tile packet work once rescanned
    //! every marker, tile part and tile-part header, so decode cost grew with
    //! the square of the tile count.

    use super::*;

    fn segment(output: &mut Vec<u8>, marker: u16, data: &[u8]) {
        output.extend_from_slice(&marker.to_be_bytes());
        output.extend_from_slice(&u16::try_from(data.len() + 2).unwrap().to_be_bytes());
        output.extend_from_slice(data);
    }

    /// One unsigned 8-bit component on a grid of 1x1 tiles, each with one
    /// tile part holding one empty packet. `htj2k` adds Part 15 signalling
    /// and the HT code-block style.
    fn one_sample_tiles(width: u32, height: u32, htj2k: bool) -> Vec<u8> {
        one_sample_tiles_with_ssiz(width, height, 7, htj2k)
    }

    /// As [`one_sample_tiles`], with the component's `Ssiz` byte (signedness
    /// in the top bit, precision minus one below it) chosen by the caller.
    fn one_sample_tiles_with_ssiz(width: u32, height: u32, ssiz: u8, htj2k: bool) -> Vec<u8> {
        let mut bytes = vec![0xff, 0x4f];
        let mut siz = vec![if htj2k { 0x40 } else { 0 }, 0];
        for value in [width, height, 0, 0, 1, 1, 0, 0] {
            siz.extend_from_slice(&value.to_be_bytes());
        }
        siz.extend_from_slice(&[0, 1, ssiz, 1, 1]);
        segment(&mut bytes, 0xff51, &siz);
        if htj2k {
            segment(&mut bytes, 0xff50, &[0, 2, 0, 0, 0, 0]);
        }
        // LRCP, one layer, no MCT or decomposition, 64x64 code-blocks, 5/3.
        let style = if htj2k { 0x40 } else { 0 };
        segment(&mut bytes, 0xff52, &[0, 0, 0, 1, 0, 0, 4, 4, style, 1]);
        // No quantisation, two guard bits and one subband exponent two above
        // the component precision.
        segment(&mut bytes, 0xff5c, &[0x40, ((ssiz & 0x7f) + 2) << 3]);
        for tile in 0..u16::try_from(width * height).unwrap() {
            let mut sot = tile.to_be_bytes().to_vec();
            sot.extend_from_slice(&15_u32.to_be_bytes());
            sot.extend_from_slice(&[0, 1]);
            segment(&mut bytes, 0xff90, &sot);
            bytes.extend_from_slice(&[0xff, 0x93, 0]);
        }
        bytes.extend_from_slice(&[0xff, 0xd9]);
        bytes
    }

    #[test]
    fn thousands_of_one_sample_tiles_inspect_and_decode() {
        for htj2k in [false, true] {
            let bytes = one_sample_tiles(64, 64, htj2k);
            let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
            assert_eq!(metadata.support, SupportStatus::Supported, "HTJ2K {htj2k}");
            let image = decode(
                &bytes,
                &DecodeOptions {
                    mode: DecodeMode::Components,
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!((image.info.width, image.info.height), (64, 64));
            let ImageData::Planes(planes) = image.data else {
                panic!("component decode returned interleaved samples");
            };
            let [plane] = planes.as_slice() else {
                panic!("one component was expected");
            };
            assert_eq!(plane.len(), 64 * 64);
            // Every tile carries only an empty packet, so its coefficients
            // are zero and every sample reconstructs to the level-shift
            // midpoint whichever block coder the code-block style selects.
            assert!(plane.iter().all(|sample| *sample == 128), "HTJ2K {htj2k}");
        }
    }

    #[test]
    fn uncoded_code_blocks_reconstruct_the_level_shifted_zero_for_each_precision() {
        // `Ssiz`, then the little-endian bytes of the sample that a zero
        // coefficient reconstructs to after any inverse DC level shift.
        let cases: [(u8, &[u8]); 5] = [
            (7, &[0x80]),
            (8, &[0x00, 0x01]),
            (11, &[0x00, 0x08]),
            (15, &[0x00, 0x80]),
            (0x87, &[0x00]),
        ];
        for (ssiz, expected) in cases {
            for htj2k in [false, true] {
                let bytes = one_sample_tiles_with_ssiz(4, 3, ssiz, htj2k);
                let image = decode(
                    &bytes,
                    &DecodeOptions {
                        mode: DecodeMode::Components,
                        ..DecodeOptions::default()
                    },
                )
                .unwrap();
                let ImageData::Planes(planes) = image.data else {
                    panic!("component decode returned interleaved samples");
                };
                let [plane] = planes.as_slice() else {
                    panic!("one component was expected");
                };
                assert_eq!(plane.len(), 4 * 3 * expected.len(), "Ssiz {ssiz:#x}");
                for sample in plane.chunks_exact(expected.len()) {
                    assert_eq!(sample, expected, "Ssiz {ssiz:#x}, HTJ2K {htj2k}");
                }
            }
        }
    }

    #[test]
    fn thousands_of_coded_tiles_round_trip_exactly() {
        let (width, height) = (256_u32, 128_u32);
        let samples = (0..width * height)
            .map(|index| (index * 37 % 251) as u8)
            .collect::<Vec<_>>();
        let info = ImageInfo::new(
            width,
            height,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Planar,
        )
        .unwrap();
        let planes =
            [Plane::new(&samples, width, height, width as usize, SampleFormat::U8).unwrap()];
        let bytes = encode(
            ImageView::Planar {
                info: &info,
                planes: &planes,
            },
            &EncodeOptions {
                format: OutputFormat::J2kCodestream,
                decomposition_levels: 2,
                tile_size: Some(TileSize {
                    width: 4,
                    height: 4,
                }),
                ..EncodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(codestream::parse(&bytes).unwrap().tiles.len(), 2048);
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let image = decode(
            &bytes,
            &DecodeOptions {
                mode: DecodeMode::Components,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(image.data, ImageData::Planes(vec![samples]));
    }
}

#[cfg(test)]
mod decode_limit_tests;
#[cfg(all(test, feature = "std"))]
mod ht_lossy_public_tests;
#[cfg(all(test, feature = "std"))]
mod ht_lossy_tests;

#[cfg(test)]
mod general_part1_tests {
    use super::*;
    use codestream::general_part1_fixture::{
        SyntheticComponent, SyntheticPacketHeaders, SyntheticSpec, SyntheticTileOverride,
        SyntheticTilePartOrder, encode, synthetic_component, synthetic_component_around_centre,
    };

    /// 5-3 with the reversible component transform over three components.
    fn fixture_spec() -> SyntheticSpec {
        let mut spec = SyntheticSpec::new(23, 17);
        spec.layers = 2;
        spec.sop = true;
        spec.eph = true;
        spec.progression = codestream::ProgressionOrder::Pcrl;
        spec.precincts = Some(vec![(3, 3), (3, 3), (4, 4)]);
        spec.component_transform = true;
        spec
    }

    fn fixture() -> (Vec<u8>, Vec<Vec<u8>>) {
        let spec = fixture_spec();
        let components = (1..=3)
            .map(|seed| synthetic_component(8, false, 23, 17, seed))
            .collect::<Vec<_>>();
        let planes = components
            .iter()
            .map(|component| component.samples.iter().map(|value| *value as u8).collect())
            .collect();
        (encode(&spec, &components), planes)
    }

    /// 9-7 with the irreversible component transform over components 0 to
    /// 2 sampled (2, 1) and a fourth component sampled (1, 3), at image
    /// origin (3, 5) and tile origin (1, 2) (B.2, B-12).
    fn subsampled_irreversible_spec() -> SyntheticSpec {
        let mut spec = SyntheticSpec::new(23, 17);
        spec.image_origin = (3, 5);
        spec.tile_origin = (1, 2);
        spec.irreversible = true;
        spec.component_transform = true;
        spec.layers = 2;
        spec.progression = codestream::ProgressionOrder::Cprl;
        spec.sampling = vec![(2, 1), (2, 1), (2, 1), (1, 3)];
        spec
    }

    fn spec_components(
        spec: &SyntheticSpec,
        count: usize,
    ) -> Vec<codestream::general_part1_fixture::SyntheticComponent> {
        (0..count)
            .map(|index| {
                let (width, height) = spec.component_dimensions(index);
                synthetic_component(8, false, width, height, index as u32 + 1)
            })
            .collect()
    }

    /// Both general-only fixtures: the 5-3 RCT fixture and the subsampled
    /// 9-7 ICT fixture.
    fn general_only_inputs() -> [Vec<u8>; 2] {
        let spec = subsampled_irreversible_spec();
        [fixture().0, encode(&spec, &spec_components(&spec, 4))]
    }

    fn component_options(layout: ComponentLayout) -> DecodeOptions {
        DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(layout)
    }

    #[test]
    fn general_part1_component_decode_follows_every_profile_route() {
        let (bytes, planes) = fixture();
        assert!(!codestream::is_algorithmic_baseline_profile(&bytes));
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);

        let options = component_options(ComponentLayout::Planar);
        let shape = decode_shape(&bytes, &options).unwrap();
        assert_eq!(
            (shape.width, shape.height, shape.output_components),
            (23, 17, 3)
        );
        let image = decode(&bytes, &options).unwrap();
        assert_eq!(image.data, ImageData::Planes(planes.clone()));

        let selected = options.with_requested_components(ComponentSelection::Indices(vec![2, 0]));
        let image = decode(&bytes, &selected).unwrap();
        assert_eq!(
            image.data,
            ImageData::Planes(vec![planes[2].clone(), planes[0].clone()])
        );

        let interleaved = decode(&bytes, &component_options(ComponentLayout::Interleaved)).unwrap();
        let expected = (0..planes[0].len())
            .flat_map(|index| planes.iter().map(move |plane| plane[index]))
            .collect::<Vec<_>>();
        assert_eq!(interleaved.data, ImageData::Interleaved(expected));
    }

    #[test]
    fn general_part1_decodes_subsampled_irreversible_components_at_odd_origins() {
        let spec = subsampled_irreversible_spec();
        let components = spec_components(&spec, 4);
        let bytes = encode(&spec, &components);
        assert!(!codestream::is_algorithmic_baseline_profile(&bytes));
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);

        let image = decode(&bytes, &component_options(ComponentLayout::Planar)).unwrap();
        let expected = [
            (2, 5, 11, 17),
            (2, 5, 11, 17),
            (2, 5, 11, 17),
            (3, 2, 23, 6),
        ];
        assert_eq!(image.component_info.len(), 4);
        for (info, (x_origin, y_origin, width, height)) in image.component_info.iter().zip(expected)
        {
            assert_eq!(
                (info.x_origin, info.y_origin, info.width, info.height),
                (x_origin, y_origin, width, height)
            );
        }
        let ImageData::Planes(planes) = &image.data else {
            panic!("planar output expected");
        };
        for (plane, component) in planes.iter().zip(&components) {
            assert_eq!(plane.len(), component.samples.len());
            let peak = plane
                .iter()
                .zip(&component.samples)
                .map(|(decoded, original)| (i64::from(*decoded) - original).abs())
                .max()
                .unwrap();
            assert!(peak <= 1, "peak error {peak}");
        }

        // Interleaving needs one shared component grid.
        let interleaved = decode(&bytes, &component_options(ComponentLayout::Interleaved));
        assert!(
            matches!(
                interleaved,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ..
                })
            ),
            "{interleaved:?}"
        );
    }

    /// The expected native plane: `div_ceil(8)` little-endian bytes per
    /// sample, sign-extended for a signed component.
    fn wide_plane(component: &SyntheticComponent) -> Vec<u8> {
        let bytes = usize::from(component.bits_per_sample.div_ceil(8));
        component
            .samples
            .iter()
            .flat_map(|value| value.to_le_bytes()[..bytes].to_vec())
            .collect()
    }

    fn little_endian(bits_per_sample: u8, signed: bool) -> SampleFormat {
        SampleFormat::with_byte_order(bits_per_sample, signed, Some(SampleEndian::Little)).unwrap()
    }

    #[test]
    fn general_part1_decodes_wide_components_through_the_public_api() {
        let mut spec = SyntheticSpec::new(23, 17);
        spec.layers = 2;
        spec.decomposition_levels = 2;
        spec.component_qcc = true;
        let components = vec![
            synthetic_component(24, true, 23, 17, 1),
            synthetic_component_around_centre(24, true, 20, 23, 17, 2),
            synthetic_component(24, true, 23, 17, 3),
        ];
        let bytes = encode(&spec, &components);
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);

        let options = component_options(ComponentLayout::Planar);
        let shape = decode_shape(&bytes, &options).unwrap();
        assert_eq!(
            (shape.width, shape.height, shape.output_components),
            (23, 17, 3)
        );
        let image = decode(&bytes, &options).unwrap();
        let planes = components.iter().map(wide_plane).collect::<Vec<_>>();
        assert_eq!(image.data, ImageData::Planes(planes.clone()));
        let formats = image
            .component_info
            .iter()
            .map(|info| info.sample_format)
            .collect::<Vec<_>>();
        assert_eq!(formats, [little_endian(24, true); 3]);
        assert_eq!(image.info.sample_format.bytes_per_sample(), 3);

        // Caller-owned planes with padded rows.
        let mut storage = formats
            .iter()
            .map(|format| vec![0x5a; (23 * format.bytes_per_sample() + 5) * 17])
            .collect::<Vec<_>>();
        let mut targets = storage
            .iter_mut()
            .zip(&formats)
            .map(|(storage, format)| {
                PlaneMut::new(storage, 23, 17, 23 * format.bytes_per_sample() + 5, *format).unwrap()
            })
            .collect::<Vec<_>>();
        let mut target = ImageViewMut::Planar {
            info: &image.info,
            planes: &mut targets,
        };
        decode_into(&bytes, &mut target, &options).unwrap();
        for ((storage, plane), format) in storage.iter().zip(&planes).zip(&formats) {
            let row = 23 * format.bytes_per_sample();
            for (actual, expected) in storage.chunks_exact(row + 5).zip(plane.chunks_exact(row)) {
                assert_eq!(&actual[..row], expected);
                assert!(actual[row..].iter().all(|byte| *byte == 0x5a));
            }
        }
    }

    /// Three 23 x 17 components of 8 bits unsigned, 12 bits signed and 20
    /// bits unsigned, so that no single sample format describes the image.
    fn mixed_precision_fixture() -> (Vec<u8>, Vec<SyntheticComponent>) {
        let mut spec = SyntheticSpec::new(23, 17);
        spec.layers = 2;
        spec.decomposition_levels = 2;
        spec.component_qcc = true;
        let components = vec![
            synthetic_component(8, false, 23, 17, 1),
            synthetic_component(12, true, 23, 17, 2),
            synthetic_component(20, false, 23, 17, 3),
        ];
        (encode(&spec, &components), components)
    }

    #[test]
    fn general_part1_decodes_components_of_mixed_precision() {
        // SIZ gives each component its own precision and signedness (A.5.1),
        // so inspection has no single image sample format. Decode, shape and
        // selection resolve components from SIZ, and each plane keeps its
        // own format.
        let (bytes, components) = mixed_precision_fixture();
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        assert!(metadata.image.is_none());

        let planes = components.iter().map(wide_plane).collect::<Vec<_>>();
        let precisions = |formats: &[SampleFormat]| {
            formats
                .iter()
                .map(|format| (format.bits_per_sample, format.signed))
                .collect::<Vec<_>>()
        };
        for (selection, order) in [
            (ComponentSelection::All, vec![0, 1, 2]),
            (ComponentSelection::Indices(vec![2, 1]), vec![2, 1]),
            (ComponentSelection::Indices(vec![1]), vec![1]),
        ] {
            let options =
                component_options(ComponentLayout::Planar).with_requested_components(selection);
            let shape = decode_shape(&bytes, &options).unwrap();
            let image = decode(&bytes, &options).unwrap();
            assert_eq!((shape.width, shape.height), (23, 17));
            assert_eq!(shape.codestream_components, 3);
            assert_eq!(usize::from(shape.output_components), order.len());
            assert_eq!(
                image.data,
                ImageData::Planes(order.iter().map(|index| planes[*index].clone()).collect())
            );
            let formats = image
                .component_info
                .iter()
                .map(|info| info.sample_format)
                .collect::<Vec<_>>();
            let expected = order
                .iter()
                .map(|index| {
                    let component = &components[*index];
                    (component.bits_per_sample, component.signed)
                })
                .collect::<Vec<_>>();
            assert_eq!(precisions(&formats), expected);
            // The image and shape describe the first selected component.
            assert_eq!(image.info.sample_format, formats[0]);
            assert_eq!(shape.sample_format, formats[0]);
        }

        // Caller-owned planes follow their component descriptors, each in
        // its own sample format, and equal the owned planes. Planes that
        // all take the format the image reports are refused before any
        // sample is written.
        let options = component_options(ComponentLayout::Planar);
        let image = decode(&bytes, &options).unwrap();
        assert_eq!(
            decode_component_info(&bytes, &options).unwrap(),
            image.component_info
        );
        let formats = image
            .component_info
            .iter()
            .map(|info| info.sample_format)
            .collect::<Vec<_>>();
        for (target_formats, served) in [
            (formats.clone(), true),
            (vec![image.info.sample_format; 3], false),
        ] {
            let mut storage = target_formats
                .iter()
                .map(|format| vec![0x5a; 23 * format.bytes_per_sample() * 17])
                .collect::<Vec<_>>();
            let mut targets = storage
                .iter_mut()
                .zip(&target_formats)
                .map(|(storage, format)| {
                    PlaneMut::new(storage, 23, 17, 23 * format.bytes_per_sample(), *format).unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &image.info,
                planes: &mut targets,
            };
            let owned = decode_into(&bytes, &mut target, &options);
            if served {
                owned.unwrap();
                assert_eq!(ImageData::Planes(storage), image.data);
            } else {
                assert!(
                    matches!(
                        owned,
                        Err(J2kError::InvalidParameter {
                            parameter: "plane.sample_format",
                            ..
                        })
                    ),
                    "{target_formats:?}: {owned:?}"
                );
                assert!(
                    storage
                        .iter()
                        .all(|plane| plane.iter().all(|byte| *byte == 0x5a)),
                    "{target_formats:?}"
                );
            }
        }
        // A selection of one format decodes into caller-owned planes.
        let single = options
            .clone()
            .with_requested_components(ComponentSelection::Indices(vec![1]));
        let image = decode(&bytes, &single).unwrap();
        let format = image.info.sample_format;
        let mut storage = vec![0x5a; 23 * format.bytes_per_sample() * 17];
        let mut targets = vec![
            PlaneMut::new(&mut storage, 23, 17, 23 * format.bytes_per_sample(), format).unwrap(),
        ];
        let mut target = ImageViewMut::Planar {
            info: &image.info,
            planes: &mut targets,
        };
        decode_into(&bytes, &mut target, &single).unwrap();
        assert_eq!(storage, planes[1]);

        // Interleaving needs one shared sample format, which the shape
        // reports as decode does; one selected component interleaves.
        let interleaved = component_options(ComponentLayout::Interleaved);
        for refused in [
            decode(&bytes, &interleaved).map(|_| ()),
            decode_shape(&bytes, &interleaved).map(|_| ()),
        ] {
            assert!(
                matches!(
                    refused,
                    Err(J2kError::Unsupported {
                        feature: UnsupportedFeature::ComponentLayout,
                        ..
                    })
                ),
                "{refused:?}"
            );
        }
        let single = interleaved.with_requested_components(ComponentSelection::Indices(vec![1]));
        let shape = decode_shape(&bytes, &single).unwrap();
        let image = decode(&bytes, &single).unwrap();
        assert_eq!(shape.sample_format, image.info.sample_format);
        assert_eq!(image.data, ImageData::Interleaved(planes[1].clone()));
        // Components outside SIZ stay invalid requests, alone or after a
        // valid one, and in either layout.
        for layout in [ComponentLayout::Planar, ComponentLayout::Interleaved] {
            for indices in [vec![3], vec![0, 3], vec![u16::MAX]] {
                let outside = component_options(layout)
                    .with_requested_components(ComponentSelection::Indices(indices.clone()));
                for result in [
                    decode(&bytes, &outside).map(|_| ()),
                    decode_shape(&bytes, &outside).map(|_| ()),
                ] {
                    assert!(
                        matches!(
                            result,
                            Err(J2kError::InvalidParameter {
                                parameter: "components",
                                ..
                            })
                        ),
                        "{layout:?} {indices:?}: {result:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn general_part1_mixed_precision_renders_planar_rgb_at_native_formats() {
        // The general presentation renders three components as RGB at their
        // own precision and signedness. Each channel keeps its format in its
        // descriptor, so only planar owned output can describe them.
        let (bytes, components) = mixed_precision_fixture();
        let options = DecodeOptions::default();
        assert!(general_part1_serves_decode(&bytes, &options));
        let image = decode(&bytes, &options).unwrap();
        assert_eq!(image.info.color_model, ColorModel::Rgb);
        assert_eq!(
            image.data,
            ImageData::Planes(components.iter().map(wide_plane).collect())
        );
        assert_eq!(
            image
                .component_info
                .iter()
                .map(|component| component.sample_format)
                .collect::<Vec<_>>(),
            [
                SampleFormat::U8,
                little_endian(12, true),
                little_endian(20, false)
            ]
        );
        let interleaved = DecodeOptions::default().with_target_layout(ComponentLayout::Interleaved);
        for result in [
            decode(&bytes, &interleaved).map(|_| ()),
            decode_shape(&bytes, &interleaved).map(|_| ()),
        ] {
            assert!(
                matches!(
                    result,
                    Err(J2kError::Unsupported {
                        feature: UnsupportedFeature::ComponentLayout,
                        ..
                    })
                ),
                "{result:?}"
            );
        }
        // A rendered request cannot select components.
        let selected = DecodeOptions::default()
            .with_requested_components(ComponentSelection::Indices(vec![1]));
        assert!(matches!(
            decode(&bytes, &selected),
            Err(J2kError::Unsupported {
                feature: UnsupportedFeature::ComponentLayout,
                ..
            })
        ));
        // Nor is a rendered caller-owned target written.
        let info = ImageInfo {
            width: 23,
            height: 17,
            components: 3,
            sample_format: SampleFormat::U8,
            color_model: ColorModel::Rgb,
            layout: ComponentLayout::Interleaved,
        };
        let mut storage = vec![0x5a; 23 * 3 * 17];
        let mut target = ImageViewMut::Interleaved {
            info: &info,
            samples: &mut storage,
            stride_bytes: 23 * 3,
        };
        let result = decode_into(&bytes, &mut target, &DecodeOptions::default());
        assert!(
            matches!(result, Err(J2kError::Unsupported { .. })),
            "{result:?}"
        );
        assert!(storage.iter().all(|byte| *byte == 0x5a));
        // A planar caller-owned target takes one sample format too.
        let info = ImageInfo {
            layout: ComponentLayout::Planar,
            ..info
        };
        let mut storage = vec![0x5a; 23 * 3 * 17];
        let (red, rest) = storage.split_at_mut(23 * 17);
        let (green, blue) = rest.split_at_mut(23 * 17);
        let mut planes = [red, green, blue]
            .map(|plane| PlaneMut::new(plane, 23, 17, 23, SampleFormat::U8).unwrap());
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        let result = decode_into(&bytes, &mut target, &DecodeOptions::default());
        assert!(
            matches!(
                result,
                Err(J2kError::Unsupported {
                    feature: UnsupportedFeature::ComponentLayout,
                    ..
                })
            ),
            "{result:?}"
        );
        assert!(storage.iter().all(|byte| *byte == 0x5a));
    }

    #[test]
    fn general_part1_component_selection_follows_the_inverse_component_transform() {
        // Part 1 reconstructs image components after the inverse RCT or ICT
        // (G.2, G.3, and the placement of G.1.2), so a selected component is
        // that reconstructed component: selecting a transformed component
        // alone returns the plane that decoding every component returns.
        let rct = fixture().0;
        let ict_spec = subsampled_irreversible_spec();
        let ict_sources = spec_components(&ict_spec, 4);
        let ict = encode(&ict_spec, &ict_sources);
        let rct_sources = (1..=3)
            .map(|seed| synthetic_component(8, false, 23, 17, seed))
            .collect::<Vec<_>>();
        for (bytes, sources, lossless) in [(rct, rct_sources, true), (ict, ict_sources, false)] {
            let options = component_options(ComponentLayout::Planar);
            let ImageData::Planes(all) = decode(&bytes, &options).unwrap().data else {
                panic!("planar output expected");
            };
            for index in 0..3_u16 {
                let selected = options
                    .clone()
                    .with_requested_components(ComponentSelection::Indices(vec![index]));
                let ImageData::Planes(planes) = decode(&bytes, &selected).unwrap().data else {
                    panic!("planar output expected");
                };
                let plane = &planes[0];
                assert_eq!(plane, &all[usize::from(index)], "component {index}");
                let source = &sources[usize::from(index)].samples;
                assert_eq!(plane.len(), source.len());
                let peak = plane
                    .iter()
                    .zip(source)
                    .map(|(decoded, source)| (i64::from(*decoded) - source).abs())
                    .max()
                    .unwrap();
                assert!(
                    peak <= if lossless { 0 } else { 1 },
                    "component {index}: peak error {peak}"
                );
            }
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn general_part1_requests_admit_a_codestream_once() {
        // Inspection, which every decode runs first, resolves the general
        // admission; decode and decode_shape reuse it, including under a
        // lowered output budget and for a codestream the admission refuses.
        fn admissions(request: impl FnOnce()) -> usize {
            let before = GENERAL_PART1_ADMISSIONS.with(core::cell::Cell::get);
            request();
            GENERAL_PART1_ADMISSIONS.with(core::cell::Cell::get) - before
        }
        let planar = component_options(ComponentLayout::Planar);
        let limited = planar
            .clone()
            .with_limits(DecodeLimits::default().with_max_output_samples(1 << 20));
        let reduced = PartialDecodeOptions::default()
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
        for bytes in general_only_inputs() {
            assert_eq!(
                admissions(|| drop(decode_partial(&bytes, &reduced).unwrap())),
                1
            );
            assert_eq!(
                admissions(|| {
                    decode_partial_info(&bytes, &reduced).unwrap();
                }),
                1
            );
            let image = decode_partial(&bytes, &reduced).unwrap();
            assert_eq!(
                admissions(|| drop(decode_partial_into_data(&bytes, &reduced, &image))),
                1
            );
            for options in [&planar, &limited] {
                assert_eq!(admissions(|| drop(decode(&bytes, options).unwrap())), 1);
                assert_eq!(
                    admissions(|| {
                        decode_shape(&bytes, options).unwrap();
                    }),
                    1
                );
                assert_eq!(
                    admissions(|| {
                        decode_component_info(&bytes, options).unwrap();
                    }),
                    1
                );
                let image = decode(&bytes, options).unwrap();
                assert_eq!(
                    admissions(|| {
                        decode_into_planes(&bytes, options, &image.info, &image.component_info, 0)
                            .unwrap();
                    }),
                    1
                );
            }
        }
        // Precision 33 is outside the general envelope: inspection's refusal
        // stands for the decode.
        let mut refused = fixture().0;
        let ssiz = codestream::parse(&refused)
            .unwrap()
            .markers
            .iter()
            .find(|segment| segment.marker.code() == 0xff51)
            .unwrap()
            .offset
            + 40;
        for component in 0..3 {
            refused[ssiz + 3 * component] = 32;
        }
        assert_eq!(
            admissions(|| assert!(decode(&refused, &planar).is_err())),
            1
        );
        assert_eq!(
            admissions(|| assert!(decode_shape(&refused, &planar).is_err())),
            1
        );
    }

    /// Decode `options` into caller-owned planes shaped by `component_info`,
    /// each row followed by `padding` bytes of 0x5a, returning the planes'
    /// storage.
    fn decode_into_planes(
        input: &[u8],
        options: &DecodeOptions,
        info: &ImageInfo,
        component_info: &[ComponentInfo],
        padding: usize,
    ) -> Result<Vec<Vec<u8>>> {
        let strides = component_info
            .iter()
            .map(|component| {
                usize::try_from(component.width).unwrap()
                    * component.sample_format.bytes_per_sample()
                    + padding
            })
            .collect::<Vec<_>>();
        let mut storage = component_info
            .iter()
            .zip(&strides)
            .map(|(component, stride)| {
                vec![0x5a; stride * usize::try_from(component.height).unwrap()]
            })
            .collect::<Vec<_>>();
        {
            let mut planes = storage
                .iter_mut()
                .zip(component_info)
                .zip(&strides)
                .map(|((samples, component), stride)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        *stride,
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info,
                planes: &mut planes,
            };
            decode_into(input, &mut target, options)?;
        }
        Ok(storage)
    }

    #[test]
    fn general_part1_caller_owned_planes_follow_component_descriptors() {
        // The subsampled fixture's components sit on (2, 1) and (1, 3)
        // grids; each caller-owned plane takes its own component's
        // dimensions, and padding after each row is preserved.
        let spec = subsampled_irreversible_spec();
        let bytes = encode(&spec, &spec_components(&spec, 4));
        for selection in [
            ComponentSelection::All,
            ComponentSelection::Indices(vec![3, 0]),
            ComponentSelection::Indices(vec![3]),
        ] {
            let options =
                component_options(ComponentLayout::Planar).with_requested_components(selection);
            let image = decode(&bytes, &options).unwrap();
            let component_info = decode_component_info(&bytes, &options).unwrap();
            assert_eq!(component_info, image.component_info, "{options:?}");
            let ImageData::Planes(planes) = &image.data else {
                panic!("planar output expected");
            };
            let padded =
                decode_into_planes(&bytes, &options, &image.info, &component_info, 3).unwrap();
            for ((padded, plane), component) in padded.iter().zip(planes).zip(&component_info) {
                let row = usize::try_from(component.width).unwrap()
                    * component.sample_format.bytes_per_sample();
                for (padded, row_samples) in
                    padded.chunks_exact(row + 3).zip(plane.chunks_exact(row))
                {
                    assert_eq!(&padded[..row], row_samples, "{options:?}");
                    assert!(padded[row..].iter().all(|byte| *byte == 0x5a));
                }
            }
        }
        // Planes of the reference image's size are refused before any
        // sample is written.
        let options = component_options(ComponentLayout::Planar);
        let image = decode(&bytes, &options).unwrap();
        let reference = vec![
            ComponentInfo {
                width: image.info.width,
                height: image.info.height,
                ..image.component_info[0]
            };
            4
        ];
        assert!(matches!(
            decode_into_planes(&bytes, &options, &image.info, &reference, 0),
            Err(J2kError::InvalidParameter {
                parameter: "plane",
                ..
            })
        ));

        // Descriptors are resolved for planar component requests that the
        // general path serves; other requests size planes from the shape.
        let profile_scoped = encode_baseline_u8_greyscale();
        for (input, options) in [
            (&bytes, component_options(ComponentLayout::Interleaved)),
            (&bytes, DecodeOptions::default()),
            (&profile_scoped, component_options(ComponentLayout::Planar)),
        ] {
            assert!(
                matches!(
                    decode_component_info(input, &options),
                    Err(J2kError::Unsupported {
                        feature: UnsupportedFeature::ComponentLayout,
                        ..
                    })
                ),
                "{options:?}"
            );
        }
        let options = component_options(ComponentLayout::Planar);
        let image = decode(&profile_scoped, &options).unwrap();
        assert_eq!(
            decode_into_planes(
                &profile_scoped,
                &options,
                &image.info,
                &image.component_info,
                2
            )
            .unwrap()[0]
                .as_chunks::<10>()
                .0
                .iter()
                .flat_map(|row| row[..8].iter().copied())
                .collect::<Vec<_>>(),
            match image.data {
                ImageData::Planes(planes) => planes[0].clone(),
                ImageData::Interleaved(_) => panic!("planar output expected"),
            }
        );
    }

    /// An 8 x 8 unsigned greyscale lossless JP2-free raw codestream that the
    /// profile-scoped baseline route serves.
    fn encode_baseline_u8_greyscale() -> Vec<u8> {
        let samples: [u8; 64] = core::array::from_fn(|index| index as u8);
        let info = ImageInfo::new(
            8,
            8,
            1,
            SampleFormat::U8,
            ColorModel::Grayscale,
            ComponentLayout::Interleaved,
        )
        .unwrap();
        let bytes = super::encode(
            ImageView::Interleaved {
                info: &info,
                samples: &samples,
                stride_bytes: 8,
            },
            &EncodeOptions::default().with_format(OutputFormat::J2kCodestream),
        )
        .unwrap();
        assert!(codestream::is_owned_baseline_profile(&bytes));
        bytes
    }

    /// `decode_partial_into` into planes sized from `image`, as bytes per
    /// plane, or the error it returns.
    fn try_decode_partial_into_data(
        input: &[u8],
        options: &PartialDecodeOptions,
        image: &Image,
    ) -> Result<Vec<Vec<u8>>> {
        let ImageData::Planes(planes) = &image.data else {
            panic!("planar output expected");
        };
        let mut buffers = planes
            .iter()
            .map(|plane| vec![0x5a; plane.len()])
            .collect::<Vec<_>>();
        {
            let mut views = buffers
                .iter_mut()
                .zip(&image.component_info)
                .map(|(samples, component)| {
                    PlaneMut::new(
                        samples,
                        component.width,
                        component.height,
                        usize::try_from(component.width).unwrap()
                            * component.sample_format.bytes_per_sample(),
                        component.sample_format,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>();
            let mut target = ImageViewMut::Planar {
                info: &image.info,
                planes: &mut views,
            };
            decode_partial_into(input, &mut target, options)?;
        }
        Ok(buffers)
    }

    /// A JP2 file around `codestream` with the minimum boxes Part 1 Annex I
    /// requires: signature, file type, header (image header and an
    /// enumerated colour specification) and contiguous codestream.
    fn wrap_jp2(codestream: &[u8], width: u32, height: u32, components: u16) -> Vec<u8> {
        let mut output = Vec::new();
        container::write_signature_box(&mut output).unwrap();
        container::write_file_type_box(&mut output, container::ContainerKind::Jp2, 0, &[]).unwrap();
        let mut children = Vec::new();
        container::write_image_header_box(
            &mut children,
            container::ImageHeaderBox {
                width,
                height,
                components,
                bits_per_component: 7,
                compression_type: 7,
                unknown_color_space: false,
                intellectual_property: false,
            },
        )
        .unwrap();
        container::write_color_specification_box(
            &mut children,
            container::ColorSpecificationBox {
                method: container::ColorSpecificationMethod::Enumerated,
                precedence: 0,
                approximation: 0,
                enumerated_color_space: Some(if components == 1 {
                    container::EnumeratedColorSpace::Greyscale
                } else {
                    container::EnumeratedColorSpace::SRgb
                }),
            },
        )
        .unwrap();
        container::write_jp2_header_box(&mut output, &children).unwrap();
        container::write_contiguous_codestream_box(&mut output, codestream).unwrap();
        output
    }

    /// 5-3 and 9-7 codestreams, raw and JP2-wrapped, across tiling, the
    /// component transformation and native subsampling.
    fn agreement_inputs() -> Vec<(String, Vec<u8>)> {
        let mut inputs = Vec::new();
        for irreversible in [false, true] {
            for (tile, sampling, transform, components) in [
                (Some(16_u32), vec![], false, 1_usize),
                (Some(24), vec![], false, 3),
                (Some(24), vec![], true, 3),
                (None, vec![], false, 3),
                (None, vec![], true, 3),
                (None, vec![(1_u8, 1_u8), (2, 2), (2, 2)], false, 3),
                (None, vec![(2, 1), (1, 2)], false, 2),
                (Some(32), vec![(1, 1), (2, 2), (2, 2)], false, 3),
            ] {
                let mut spec = SyntheticSpec::new(64, 64);
                spec.tile_size = tile.map(|t| (t, t));
                spec.irreversible = irreversible;
                spec.component_transform = transform;
                spec.sampling = sampling.clone();
                spec.layers = 2;
                let raw = encode(&spec, &spec_components(&spec, components));
                let label = format!(
                    "97={irreversible} tile={tile:?} samp={sampling:?} mct={transform} c={components}"
                );
                let jp2 = wrap_jp2(&raw, 64, 64, components as u16);
                inputs.push((format!("raw {label}"), raw));
                inputs.push((format!("jp2 {label}"), jp2));
            }
        }
        inputs
    }

    /// Regions, a tile, discard levels, component selections, a layer limit
    /// and both component domains.
    fn agreement_requests() -> Vec<PartialDecodeOptions> {
        let mut requests = Vec::new();
        for (region, tile) in [
            (None, None),
            (
                Some(Region {
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                }),
                None,
            ),
            (
                Some(Region {
                    x: 8,
                    y: 4,
                    width: 40,
                    height: 44,
                }),
                None,
            ),
            (
                None,
                Some(TileSelection {
                    tile_x: 1,
                    tile_y: 0,
                }),
            ),
        ] {
            for discard_levels in [0_u8, 1, 2] {
                for components in [
                    ComponentSelection::All,
                    ComponentSelection::Indices(vec![0]),
                    ComponentSelection::Indices(vec![1, 0]),
                ] {
                    for layers in [None, Some(1)] {
                        for domain in [ComponentDomain::Image, ComponentDomain::Codestream] {
                            let mut options = PartialDecodeOptions {
                                region,
                                tile,
                                resolution: ResolutionLevel::Reduced { discard_levels },
                                components: components.clone(),
                                max_quality_layers: layers,
                                ..PartialDecodeOptions::default()
                            };
                            options.component_domain = domain;
                            requests.push(options);
                        }
                    }
                }
            }
        }
        requests
    }

    /// Every partial description and the work plan follow the partial decode:
    /// each succeeds exactly when the decode does, with the decode's output
    /// description, component descriptors and route.
    #[test]
    fn general_part1_partial_descriptions_and_work_plans_follow_decode() {
        let mut failures = Vec::new();
        for (name, input) in agreement_inputs() {
            for options in agreement_requests() {
                let decoded = decode_partial_routed(&input, &options);
                let info = decode_partial_info(&input, &options);
                let component_info = decode_partial_component_info(&input, &options);
                let plan = plan_partial_decode_work(&input, &options);
                let mut issues = Vec::new();
                match &decoded {
                    Ok((image, route)) => {
                        if info.as_ref().ok() != Some(&image.info) {
                            issues.push(format!("description {info:?}"));
                        }
                        if component_info.as_ref().ok() != Some(&image.component_info) {
                            issues.push(format!("component descriptors {component_info:?}"));
                        }
                        let planned_general = matches!(
                            partial_decode_target(&input, &options),
                            Ok(PartialTarget::General(_))
                        );
                        if planned_general != (*route == DecodeRoute::GeneralPart1) {
                            issues.push(format!(
                                "target general {planned_general}, decode {route:?}"
                            ));
                        }
                        match &plan {
                            Ok(plan) => {
                                let size = (
                                    plan.selected_resolution.width,
                                    plan.selected_resolution.height,
                                );
                                if !plan.full_image_full_resolution_fallback
                                    && size != (image.info.width, image.info.height)
                                {
                                    issues.push(format!("plan size {size:?}"));
                                }
                            }
                            Err(error) => issues.push(format!("plan {error:?}")),
                        }
                    }
                    Err(_) => {
                        for (what, ok) in [
                            ("description", info.is_ok()),
                            ("component descriptors", component_info.is_ok()),
                            ("plan", plan.is_ok()),
                        ] {
                            if ok {
                                issues.push(format!("{what} succeeds where decode refuses"));
                            }
                        }
                    }
                }
                for issue in issues {
                    failures.push(format!("{name}, {options:?}: {issue}"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// At a reduction, the work plan drops a tile that the full-resolution
    /// region meets but whose reduced projection on the reference grid misses
    /// the reduced region (ISO/IEC 15444-1:2024 B.5, equation B-14): the
    /// decode reads no sample of it.
    #[test]
    fn reduced_work_plan_drops_tiles_outside_the_reduced_region() {
        let mut spec = SyntheticSpec::new(9, 3);
        spec.tile_size = Some((3, 3));
        spec.decomposition_levels = 1;
        spec.irreversible = true;
        let input = encode(&spec, &spec_components(&spec, 2));
        // Tiles 1 and 2 span columns 3..6 and 6..9; at one discarded level
        // they project to 2..3 and 3..5, and the region's columns 5..7 to 3..4.
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 5,
                y: 0,
                width: 2,
                height: 3,
            }),
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..PartialDecodeOptions::default()
        };
        let (image, route) = decode_partial_routed(&input, &options).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!((image.info.width, image.info.height), (1, 2));
        let plan = plan_partial_decode_work(&input, &options).unwrap();
        assert_eq!(
            plan.selected_tiles
                .iter()
                .map(|tile| tile.tile_index)
                .collect::<Vec<_>>(),
            vec![2]
        );
        let full = PartialDecodeOptions {
            resolution: ResolutionLevel::Full,
            ..options
        };
        let plan = plan_partial_decode_work(&input, &full).unwrap();
        assert_eq!(
            plan.selected_tiles
                .iter()
                .map(|tile| tile.tile_index)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    /// The compatibility crop serves whole-image and region requests of a
    /// single-tile 9-7 ICT codestream at full resolution and at no discarded
    /// level; its plane descriptors are described without decoding, equal
    /// the decode's, and size a caller-owned target that receives the same
    /// samples.
    #[test]
    fn compatibility_crop_component_descriptors_follow_decode() {
        let mut spec = SyntheticSpec::new(64, 64);
        spec.irreversible = true;
        spec.component_transform = true;
        spec.layers = 2;
        let input = encode(&spec, &spec_components(&spec, 3));
        for resolution in [
            ResolutionLevel::Full,
            ResolutionLevel::Reduced { discard_levels: 0 },
        ] {
            for (region, components) in [
                (None, ComponentSelection::All),
                (
                    Some(Region {
                        x: 5,
                        y: 9,
                        width: 17,
                        height: 11,
                    }),
                    ComponentSelection::Indices(vec![2, 0]),
                ),
            ] {
                let options = PartialDecodeOptions {
                    resolution,
                    region,
                    components,
                    ..PartialDecodeOptions::default()
                };
                let (image, route) = decode_partial_routed(&input, &options).unwrap();
                assert_eq!(route, DecodeRoute::ProfileScoped);
                assert!(matches!(
                    partial_decode_target(&input, &options),
                    Ok(PartialTarget::CompatibilityCrop(info)) if info == image.info
                ));
                assert_eq!(
                    decode_partial_component_info(&input, &options).unwrap(),
                    image.component_info
                );
                let ImageData::Planes(planes) = &image.data else {
                    panic!("planar output expected");
                };
                assert_eq!(
                    &try_decode_partial_into_data(&input, &options, &image).unwrap(),
                    planes
                );
            }
        }
    }

    /// The general work plan names exactly the tiles the decode reads. A
    /// whole-image reduced request reads every tile, including one whose
    /// reduced projection is empty (B-14), so that damage anywhere fails
    /// closed; a region on a subsampled component reads only the tiles whose
    /// tile-components meet the region's projection on that component's grid
    /// (B-2, B-12), not every tile its reference-grid projection meets.
    #[test]
    fn general_work_plan_names_the_tiles_the_decode_reads() {
        let tiles = |input: &[u8], options: &PartialDecodeOptions| {
            plan_partial_decode_work(input, options)
                .unwrap()
                .selected_tiles
                .iter()
                .map(|tile| tile.tile_index)
                .collect::<Vec<_>>()
        };
        // Columns 3 to 12 on tiles from column 1, three wide: tile 0 holds
        // column 3 alone, which projects to no column at one discarded level
        // (ceil(3 / 2) = ceil(4 / 2) = 2).
        let mut spec = SyntheticSpec::new(9, 3);
        spec.image_origin = (3, 0);
        spec.tile_origin = (1, 0);
        spec.tile_size = Some((3, 3));
        spec.decomposition_levels = 1;
        let input = encode(&spec, &spec_components(&spec, 1));
        let whole = PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..PartialDecodeOptions::default()
        };
        let (image, route) = decode_partial_routed(&input, &whole).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!((image.info.width, image.info.height), (4, 2));
        assert_eq!(tiles(&input, &whole), vec![0, 1, 2, 3]);

        // One component on a grid of horizontal separation 2, tiles three
        // columns wide: tile 1 spans reference columns 3..6, component
        // column 2, and tile 2 columns 6..9, component columns 3 and 4. The
        // region's columns 5..7 meet both tiles on the reference grid but
        // only component column 3, in tile 2.
        let mut spec = SyntheticSpec::new(9, 3);
        spec.tile_size = Some((3, 3));
        spec.sampling = vec![(2, 1)];
        spec.decomposition_levels = 1;
        let input = encode(&spec, &spec_components(&spec, 1));
        let region = PartialDecodeOptions {
            region: Some(Region {
                x: 5,
                y: 0,
                width: 2,
                height: 3,
            }),
            ..PartialDecodeOptions::default()
        };
        let (image, route) = decode_partial_routed(&input, &region).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!(image.component_info[0].width, 1);
        assert_eq!(tiles(&input, &region), vec![2]);
    }

    /// A full component decode and its shape succeed together, caller-owned
    /// output equals every general Part 1 decode, and the
    /// component descriptors, which only the general Part 1 path and the HT
    /// component grids resolve, describe every general Part 1 decode: a
    /// component request that the owned baseline decode admits by profile but
    /// refuses at header validation reaches the general Part 1 path instead.
    #[test]
    fn general_part1_full_component_decode_follows_its_shape() {
        let mut failures = Vec::new();
        for (name, input) in agreement_inputs() {
            for selection in [
                ComponentSelection::All,
                ComponentSelection::Indices(vec![1, 0]),
            ] {
                for layers in [None, Some(1)] {
                    let options = component_options(ComponentLayout::Planar)
                        .with_requested_components(selection.clone())
                        .with_max_quality_layers(layers);
                    let decoded = decode_with_route(&input, &options);
                    let shape = decode_shape(&input, &options);
                    let component_info = decode_component_info(&input, &options);
                    let agrees = match &decoded {
                        Ok((image, route)) => {
                            shape.is_ok()
                                && (*route != DecodeRoute::GeneralPart1
                                    || component_info.as_ref().ok() == Some(&image.component_info))
                        }
                        Err(_) => shape.is_err() && component_info.is_err(),
                    };
                    // Caller-owned planes equal a general Part 1 decode's,
                    // including the owned baseline requests that reach it.
                    if let Ok((image, DecodeRoute::GeneralPart1)) = &decoded
                        && let ImageData::Planes(planes) = &image.data
                        && decode_into_planes(
                            &input,
                            &options,
                            &image.info,
                            &image.component_info,
                            0,
                        )
                        .as_ref()
                        .ok()
                            != Some(planes)
                    {
                        failures.push(format!(
                            "{name}, {selection:?}, {layers:?}: caller-owned planes differ"
                        ));
                    }
                    if !agrees {
                        failures.push(format!(
                            "{name}, {selection:?}, {layers:?}: decode {:?}, shape {:?}, \
                             descriptors {:?}",
                            decoded.map(|(_, route)| route),
                            shape.map(drop),
                            component_info.map(drop),
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The description of the two-by-two multi-tile region route is its
    /// decode's output, and the profile-scoped description and decode agree
    /// with or without a layer limit, whichever route serves or refuses.
    #[test]
    fn two_by_two_region_description_follows_its_decode() {
        let mut spec = SyntheticSpec::new(4, 2);
        spec.tile_size = Some((2, 2));
        spec.decomposition_levels = 0;
        let input = encode(&spec, &spec_components(&spec, 1));
        let options = PartialDecodeOptions::default().with_region(Some(Region {
            x: 2,
            y: 0,
            width: 2,
            height: 2,
        }));
        let (mut metadata, general) =
            inspect_with_general_part1(&input, &InspectOptions::default()).unwrap();
        // The route serves inputs that inspection classifies as needing a
        // partial decode mode; this synthetic input stands in for them.
        metadata.support = SupportStatus::Unsupported {
            feature: UnsupportedFeature::PartialDecodeMode,
            detail: "multi-tile region".into(),
        };
        assert!(is_multitile_partial_region_request(&metadata, &options).is_some());
        let image = decode_owned_multitile_partial_region(&input, &metadata, &options)
            .unwrap()
            .unwrap();
        assert_eq!(
            multitile_partial_region_target_info(&input, &metadata, &options).unwrap(),
            Some(image.info.clone())
        );
        // Before that route, the profile-scoped chain serves or refuses the
        // request, with or without a layer limit, and its description agrees.
        for request in [options.clone(), options.with_max_quality_layers(Some(1))] {
            let decoded = decode_partial_profile_scoped(&input, &metadata, &request)
                .map(|(image, _)| image.info);
            let described = profile_scoped_target_info(&input, &metadata, &request, &general);
            assert_eq!(
                alloc::format!("{described:?}"),
                alloc::format!("{decoded:?}")
            );
        }
    }

    /// A damaged packet in a tile that a general Part 1 request does not
    /// select is never read: a tile request decodes as from the undamaged
    /// codestream, while the whole-image request, which reads that tile,
    /// fails closed.
    #[test]
    fn a_damaged_packet_fails_only_the_partial_requests_that_read_its_tile() {
        let mut spec = subsampled_irreversible_spec();
        spec.tile_size = Some((8, 8));
        let input = encode(&spec, &spec_components(&spec, 4));
        // Keep two bytes of the last tile-part's packets.
        let last_sot = input
            .windows(2)
            .rposition(|bytes| bytes == [0xff, 0x90])
            .unwrap();
        let body = last_sot
            + input[last_sot..]
                .windows(2)
                .position(|bytes| bytes == [0xff, 0x93])
                .unwrap()
            + 2;
        let mut damaged = input[..body + 2].to_vec();
        let length = u32::try_from(body + 2 - last_sot).unwrap();
        damaged[last_sot + 6..last_sot + 10].copy_from_slice(&length.to_be_bytes());
        damaged.extend_from_slice(&[0xff, 0xd9]);

        let tile = PartialDecodeOptions::default().with_tile(Some(TileSelection {
            tile_x: 0,
            tile_y: 0,
        }));
        let (image, route) = decode_partial_routed(&damaged, &tile).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!(decode_partial_routed(&input, &tile).unwrap().0, image);
        assert!(refused_or_served_by_general_part1(&damaged, &tile));

        let whole = PartialDecodeOptions::default();
        assert_eq!(
            decode_partial_routed(&input, &whole).unwrap().1,
            DecodeRoute::GeneralPart1
        );
        let refusal = decode_partial(&damaged, &whole).unwrap_err();
        assert!(
            !matches!(
                refusal,
                J2kError::Unsupported { .. } | J2kError::InternalInvariant { .. }
            ),
            "{refusal:?}"
        );
    }

    /// The selective discard route checks its planned geometry against the
    /// decoded planes and reports a mismatch as an internal invariant.
    #[test]
    fn selective_discard_reports_a_mispredicted_geometry() {
        let spec = SyntheticSpec::new(64, 64);
        let input = encode(&spec, &spec_components(&spec, 1));
        let options = PartialDecodeOptions::default()
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
        let metadata = inspect(&input, &InspectOptions::default()).unwrap();
        let served = decode_owned_selective_part1_discard(&input, &metadata, &options)
            .unwrap()
            .unwrap();
        assert_eq!(decode_partial(&input, &options).unwrap(), served);

        MISPREDICT_DISCARD_GEOMETRY.with(|seam| seam.set(true));
        let mispredicted = decode_partial(&input, &options);
        MISPREDICT_DISCARD_GEOMETRY.with(|seam| seam.set(false));
        assert!(
            matches!(mispredicted, Err(J2kError::InternalInvariant { .. })),
            "{mispredicted:?}"
        );
    }

    /// The target description and `decode_partial` choose the same route for
    /// multi-tile spatial windows, inside and outside the direct profiles:
    /// the description is the image's, and caller-owned output equals
    /// `decode_partial` byte for byte.
    #[test]
    fn general_part1_caller_owned_windows_keep_the_decode_partial_route() {
        let mut profile_scoped = 0;
        let mut general = 0;
        for irreversible in [false, true] {
            for transform in [false, true] {
                for tile in [16_u32, 24, 32] {
                    for components in [1_usize, 3] {
                        if transform && components == 1 {
                            continue;
                        }
                        let mut spec = SyntheticSpec::new(64, 64);
                        spec.tile_size = Some((tile, tile));
                        spec.irreversible = irreversible;
                        spec.component_transform = transform;
                        let input = encode(&spec, &spec_components(&spec, components));
                        for region in [
                            None,
                            Some(Region {
                                x: 0,
                                y: 0,
                                width: 32,
                                height: 32,
                            }),
                            Some(Region {
                                x: 8,
                                y: 4,
                                width: 40,
                                height: 44,
                            }),
                        ] {
                            for discard_levels in [0_u8, 1, 2] {
                                for selection in [
                                    ComponentSelection::All,
                                    ComponentSelection::Indices(vec![0]),
                                ] {
                                    let options = PartialDecodeOptions {
                                        region,
                                        resolution: ResolutionLevel::Reduced { discard_levels },
                                        components: selection,
                                        ..PartialDecodeOptions::default()
                                    };
                                    let label = format!(
                                        "9-7 {irreversible}, transform {transform}, tile {tile}, \
                                         {components} components, {options:?}"
                                    );
                                    let planned_general = matches!(
                                        partial_decode_target(&input, &options),
                                        Ok(PartialTarget::General(_))
                                    );
                                    let Ok((image, route)) =
                                        decode_partial_routed(&input, &options)
                                    else {
                                        assert!(
                                            decode_partial_info(&input, &options).is_err(),
                                            "{label}"
                                        );
                                        continue;
                                    };
                                    // Spatial windows: the description names the
                                    // route that decodes. A whole-image request on
                                    // a multi-tile 9-7 input can reach the
                                    // compatibility crop, whose whole-image decode
                                    // refuses it only while decoding; caller-owned
                                    // output keeps decode_partial's route there.
                                    if region.is_some() {
                                        assert_eq!(
                                            planned_general,
                                            route == DecodeRoute::GeneralPart1,
                                            "{label}"
                                        );
                                        assert_eq!(
                                            decode_partial_info(&input, &options).unwrap(),
                                            image.info,
                                            "{label}"
                                        );
                                        assert_eq!(
                                            decode_partial_component_info(&input, &options)
                                                .unwrap_or_else(|error| {
                                                    panic!("{label}: {error:?}")
                                                }),
                                            image.component_info,
                                            "{label}"
                                        );
                                    }
                                    match route {
                                        DecodeRoute::GeneralPart1 => general += 1,
                                        _ => profile_scoped += 1,
                                    }
                                    let ImageData::Planes(planes) = &image.data else {
                                        panic!("planar output expected");
                                    };
                                    assert_eq!(
                                        &try_decode_partial_into_data(&input, &options, &image)
                                            .unwrap_or_else(|error| panic!("{label}: {error:?}")),
                                        planes,
                                        "{label}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        // Both kinds of request occur: windows that a profile-scoped route
        // serves, which the description once took from the general plan,
        // and requests that only the general path serves.
        assert!(profile_scoped > 0);
        assert!(general > 0);
    }

    /// A synthetic codestream with the structure of the Profile-0 P0.07
    /// route: 2048 by 2048 signed 12-bit three-component 5-3 on 128 by 128
    /// tiles, SOP and EPH, RLCP over eight layers, PLT in every tile-part,
    /// and tile zero split by tile POCs into resolutions 0 to 2 and 3, its
    /// second tile-part after every other tile. Only its structure follows
    /// the route; the samples are synthetic.
    fn p0_07_shaped_fixture() -> Vec<u8> {
        let mut spec = SyntheticSpec::new(2048, 2048);
        spec.tile_size = Some((128, 128));
        spec.sop = true;
        spec.eph = true;
        spec.progression = codestream::ProgressionOrder::Rlcp;
        spec.layers = 8;
        spec.decomposition_levels = 3;
        spec.code_block_exponents = (6, 6);
        spec.guard_bits = 1;
        spec.packet_lengths = codestream::general_part1_fixture::SyntheticPacketLengths::Plt;
        spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        let volume =
            |resolution_start, resolution_end| codestream::general_part1_fixture::SyntheticPoc {
                resolution_start,
                component_start: 0,
                layer_end: 9,
                resolution_end,
                component_end: 3,
                progression: codestream::ProgressionOrder::Lrcp,
            };
        let mut tile_zero = SyntheticTileOverride::new(0, spec.clone());
        // The second volume restarts at resolution zero; only resolution 3
        // remains to be sent, so it alone forms the second tile-part.
        tile_zero.poc_segments = vec![vec![volume(0, 3)], vec![volume(0, 8)]];
        spec.tile_overrides = vec![tile_zero];
        let components = (0..3)
            .map(|component| SyntheticComponent {
                bits_per_sample: 12,
                signed: true,
                samples: (0..2048_i64 * 2048)
                    .map(|sample| ((sample % 2048 + sample / 2048 + component) % 64) - 32)
                    .collect(),
            })
            .collect::<Vec<_>>();
        let mut bytes = encode(&spec, &components);
        // Rsiz names Profile 0, tile zero's first tile-part leaves its
        // tile-part count unspecified, and the reversible exponents take the
        // route's values; the coded data stays decodable.
        let parsed = codestream::parse(&bytes).unwrap();
        let first_sot = parsed
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Sot)
            .unwrap();
        bytes[first_sot.data_offset + 7] = 0;
        let siz = parsed
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Siz)
            .unwrap();
        bytes[siz.data_offset..siz.data_offset + 2].copy_from_slice(&1_u16.to_be_bytes());
        let qcd = parsed
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Qcd)
            .unwrap();
        assert_eq!(qcd.data_len, 11);
        bytes[qcd.data_offset] = 1 << 5;
        for (offset, exponent) in [14_u8, 15, 15, 16, 15, 15, 16, 15, 15, 16]
            .iter()
            .enumerate()
        {
            bytes[qcd.data_offset + 1 + offset] = exponent << 3;
        }
        bytes
    }

    #[test]
    fn p0_07_shaped_caller_owned_window_keeps_its_route() {
        let input = p0_07_shaped_fixture();
        let parsed = codestream::parse(&input).unwrap();
        assert!(
            codestream::is_supported_part1_p0_07_progression_change_component_profile(
                &input, &parsed
            )
        );
        let options = PartialDecodeOptions {
            region: Some(Region {
                x: 0,
                y: 0,
                width: 128,
                height: 128,
            }),
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        };
        let (image, route) = decode_partial_routed(&input, &options).unwrap();
        assert_eq!(route, DecodeRoute::ProfileScoped);
        // The description comes from the P0.07 route, not the general plan.
        assert!(matches!(
            partial_decode_target(&input, &options),
            Ok(PartialTarget::Profile(info)) if info == image.info
        ));
        assert_eq!(decode_partial_info(&input, &options).unwrap(), image.info);
        assert_eq!(
            decode_partial_component_info(&input, &options).unwrap(),
            image.component_info
        );
        let ImageData::Planes(planes) = &image.data else {
            panic!("planar output expected");
        };
        assert_eq!(
            &try_decode_partial_into_data(&input, &options, &image).unwrap(),
            planes
        );
    }

    #[test]
    fn general_part1_whole_image_partial_requests_read_every_tile() {
        // A region or tile equal to the image area is the whole-image
        // request, which reads every tile so that damaged packet data in
        // any of them fails closed.
        let spec = subsampled_irreversible_spec();
        let bytes = encode(&spec, &spec_components(&spec, 4));
        let parsed = codestream::parse(&bytes).unwrap();
        let (width, height) = (parsed.image_width(), parsed.image_height());
        let whole = Region {
            x: 0,
            y: 0,
            width,
            height,
        };
        let inner = Region {
            x: 1,
            width: width - 1,
            ..whole
        };
        let plan = |options: &PartialDecodeOptions| {
            let (metadata, general) =
                inspect_with_general_part1(&bytes, &InspectOptions::default()).unwrap();
            plan_general_part1_partial(&bytes, &metadata, options, general)
                .unwrap()
                .unwrap()
        };
        for discard_levels in [0, 1] {
            let reduced = PartialDecodeOptions::default()
                .with_resolution(ResolutionLevel::Reduced { discard_levels });
            assert_eq!(plan(&reduced).request().region, None);
            assert_eq!(
                plan(&reduced.clone().with_region(Some(whole)))
                    .request()
                    .region,
                None
            );
            let region = plan(&reduced.clone().with_region(Some(inner)))
                .request()
                .region
                .unwrap();
            assert_eq!(
                (region.x0(), region.x1()),
                (spec.image_origin.0 + 1, spec.image_origin.0 + width)
            );
        }
    }

    #[test]
    fn sample_format_storage_widths_cover_every_part1_precision() {
        for (format, bits, signed, order) in [
            (SampleFormat::U32_LE, 32, false, SampleEndian::Little),
            (SampleFormat::U32_BE, 32, false, SampleEndian::Big),
            (SampleFormat::I32_LE, 32, true, SampleEndian::Little),
            (SampleFormat::I32_BE, 32, true, SampleEndian::Big),
        ] {
            assert_eq!(
                format,
                SampleFormat::with_byte_order(bits, signed, Some(order)).unwrap()
            );
            assert_eq!(format.bytes_per_sample(), 4);
        }
        for (bits, bytes) in [
            (1, 1),
            (8, 1),
            (9, 2),
            (16, 2),
            (17, 3),
            (24, 3),
            (25, 4),
            (32, 4),
            (38, 5),
        ] {
            let order = (bits > 8).then_some(SampleEndian::Little);
            let format = SampleFormat::with_byte_order(bits, false, order).unwrap();
            assert_eq!(format.bytes_per_sample(), bytes, "{bits} bits");
        }
    }

    #[test]
    fn general_part1_interleaves_wide_components_and_refuses_beyond_thirty_two_bits() {
        let mut spec = SyntheticSpec::new(19, 11);
        spec.layers = 2;
        spec.decomposition_levels = 1;
        spec.component_transform = true;
        let components = (1..=3)
            .map(|seed| synthetic_component_around_centre(32, false, 27, 19, 11, seed))
            .collect::<Vec<_>>();
        let bytes = encode(&spec, &components);
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);
        let options = component_options(ComponentLayout::Interleaved);
        let shape = decode_shape(&bytes, &options).unwrap();
        assert_eq!(shape.sample_format, SampleFormat::U32_LE);
        let image = decode(&bytes, &options).unwrap();
        assert_eq!(image.info.sample_format, SampleFormat::U32_LE);
        let planes = components.iter().map(wide_plane).collect::<Vec<_>>();
        let expected = (0..19 * 11)
            .flat_map(|index| {
                planes
                    .iter()
                    .flat_map(move |plane| plane[index * 4..index * 4 + 4].to_vec())
            })
            .collect::<Vec<_>>();
        assert_eq!(image.data, ImageData::Interleaved(expected));

        // SIZ precision 33 and 38 stay outside every route.
        let ssiz = codestream::parse(&bytes)
            .unwrap()
            .markers
            .iter()
            .find(|segment| segment.marker.code() == 0xff51)
            .unwrap()
            .offset
            + 40;
        for precision in [33_u8, 38] {
            let mut wide = bytes.clone();
            for component in 0..3 {
                wide[ssiz + 3 * component] = precision - 1;
            }
            let metadata = inspect(&wide, &InspectOptions::default()).unwrap();
            assert_ne!(metadata.support, SupportStatus::Supported);
            let result = decode(&wide, &component_options(ComponentLayout::Planar));
            assert!(
                matches!(result, Err(J2kError::Unsupported { .. })),
                "{result:?}"
            );
        }
    }

    #[test]
    fn general_part1_inputs_render_only_as_greyscale_or_rgb() {
        let [rgb, four_subsampled] = general_only_inputs();
        // Three components render as RGB through the general presentation.
        assert_general_presentation_renders(&rgb);
        // Four components have no rendered colour model without channel
        // metadata.
        for result in [
            decode(&four_subsampled, &DecodeOptions::default()).map(|_| ()),
            decode_shape(&four_subsampled, &DecodeOptions::default()).map(|_| ()),
        ] {
            assert!(
                matches!(
                    result,
                    Err(J2kError::Unsupported {
                        feature: UnsupportedFeature::ColorModel,
                        ..
                    })
                ),
                "{result:?}"
            );
        }
        // A whole-image quality-layer limit stays outside every route.
        for bytes in general_only_inputs() {
            let result = decode(
                &bytes,
                &component_options(ComponentLayout::Planar).with_max_quality_layers(Some(1)),
            );
            assert!(
                matches!(result, Err(J2kError::Unsupported { .. })),
                "{result:?}"
            );
        }
    }

    #[test]
    fn general_part1_inputs_serve_whole_image_partial_requests() {
        for bytes in general_only_inputs() {
            assert_general_partial_service(&bytes);
        }
    }

    fn refused_as(result: Result<()>, expected: UnsupportedFeature) -> bool {
        matches!(result, Err(J2kError::Unsupported { feature, .. }) if feature == expected)
    }

    /// Whole-image, region, tile, reduced and layer-limited component
    /// requests are served by the general path, consistently across routes,
    /// and a region is the matching crop of the image-area decode; empty and
    /// conflicting selections are refused.
    fn assert_general_partial_service(bytes: &[u8]) {
        let reduced = PartialDecodeOptions::default()
            .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 });
        for options in [PartialDecodeOptions::default(), reduced.clone()] {
            let (image, route) = decode_partial_with_route(bytes, &options).unwrap();
            assert_eq!(route, DecodeRoute::GeneralPart1);
            assert_eq!(decode_partial(bytes, &options).unwrap(), image);
            assert_eq!(decode_partial_info(bytes, &options).unwrap(), image.info);
            assert_eq!(
                decode_partial_component_info(bytes, &options).unwrap(),
                image.component_info
            );
        }
        let full = decode(bytes, &component_options(ComponentLayout::Planar)).unwrap();
        assert_eq!(
            decode_partial(bytes, &PartialDecodeOptions::default()).unwrap(),
            full
        );
        // A region that covers the whole image is the whole-image request.
        let whole = reduced.clone().with_region(Some(Region {
            x: 0,
            y: 0,
            width: full.info.width,
            height: full.info.height,
        }));
        assert_eq!(
            decode_partial_with_route(bytes, &whole).unwrap(),
            decode_partial_with_route(bytes, &reduced).unwrap()
        );
        assert_eq!(
            decode_partial_info(bytes, &whole).unwrap(),
            decode_partial_info(bytes, &reduced).unwrap()
        );
        assert_eq!(
            decode_partial_component_info(bytes, &whole).unwrap(),
            decode_partial_component_info(bytes, &reduced).unwrap()
        );
        let parsed = codestream::parse(bytes).unwrap();
        let image = parsed.siz.image_reference_rect().unwrap();
        let (width, height) = (full.info.width, full.info.height);
        for discard_levels in [0, 1] {
            let base = PartialDecodeOptions::default()
                .with_resolution(ResolutionLevel::Reduced { discard_levels });
            let whole = decode_partial(bytes, &base).unwrap();
            for region in [
                Region {
                    x: 2,
                    y: 3,
                    width: 9,
                    height: 7,
                },
                Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                Region {
                    x: width - 3,
                    y: height - 2,
                    width: 3,
                    height: 2,
                },
                Region {
                    x: 1,
                    y: height / 2,
                    width: width - 1,
                    height: 1,
                },
            ] {
                let options = base.clone().with_region(Some(region));
                // The region holds no sample of the unit grid or of a
                // component at this resolution.
                let empty_span = |start: u32, length: u32, separation: u8| {
                    let divisor = u32::from(separation) << discard_levels;
                    start.div_ceil(divisor) == (start + length).div_ceil(divisor)
                };
                let empty = core::iter::once((1, 1))
                    .chain(full.component_info.iter().map(|component| {
                        (
                            component.horizontal_separation,
                            component.vertical_separation,
                        )
                    }))
                    .any(|(horizontal, vertical)| {
                        empty_span(image.x0() + region.x, region.width, horizontal)
                            || empty_span(image.y0() + region.y, region.height, vertical)
                    });
                if empty {
                    for result in [
                        decode_partial(bytes, &options).map(drop),
                        decode_partial_info(bytes, &options).map(drop),
                        decode_partial_component_info(bytes, &options).map(drop),
                        plan_partial_decode_work(bytes, &options).map(drop),
                    ] {
                        assert!(
                            matches!(
                                result,
                                Err(J2kError::InvalidParameter {
                                    parameter: "region",
                                    ..
                                })
                            ),
                            "{region:?} at {discard_levels}: {result:?}"
                        );
                    }
                    continue;
                }
                assert!(refused_or_served_by_general_part1(bytes, &options));
                let part = decode_partial(bytes, &options).unwrap();
                assert_eq!(
                    part,
                    crop(&whole, &part.component_info, &part.info),
                    "{region:?} at {discard_levels}"
                );
                // Each component's window starts at the ceiling projection
                // of the region onto its grid at this resolution (B-2, B-14).
                for component in &part.component_info {
                    let divisor = |separation: u8| u32::from(separation) << discard_levels;
                    assert_eq!(
                        (component.x_origin, component.y_origin),
                        (
                            (image.x0() + region.x)
                                .div_ceil(divisor(component.horizontal_separation)),
                            (image.y0() + region.y)
                                .div_ceil(divisor(component.vertical_separation)),
                        )
                    );
                }
                let layered = options.clone().with_max_quality_layers(Some(1));
                assert_layer_limit_served(bytes, &layered);
            }
            // A tile request is the region of the tile's part of the image.
            for tile in codestream::tile_regions(&parsed).unwrap() {
                let options = base.clone().with_tile(Some(TileSelection {
                    tile_x: tile.tile_x,
                    tile_y: tile.tile_y,
                }));
                let region = base.clone().with_region(Some(Region {
                    x: tile.x,
                    y: tile.y,
                    width: tile.width,
                    height: tile.height,
                }));
                match decode_partial(bytes, &region) {
                    Ok(expected) => {
                        assert!(refused_or_served_by_general_part1(bytes, &options));
                        assert_eq!(decode_partial(bytes, &options).unwrap(), expected);
                    }
                    Err(J2kError::InvalidParameter { .. }) => assert!(matches!(
                        decode_partial(bytes, &options),
                        Err(J2kError::InvalidParameter {
                            parameter: "tile",
                            ..
                        })
                    )),
                    Err(error) => panic!("{tile:?}: {error}"),
                }
            }
        }
        assert_layer_limit_served(bytes, &reduced.clone().with_max_quality_layers(Some(1)));
        assert!(refused_or_served_by_general_part1(
            bytes,
            &PartialDecodeOptions::default()
        ));
        // Both a region and a tile, and a tile outside the grid, are refused.
        for options in [
            PartialDecodeOptions::default()
                .with_region(Some(Region {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                }))
                .with_tile(Some(TileSelection {
                    tile_x: 0,
                    tile_y: 0,
                })),
            PartialDecodeOptions::default().with_tile(Some(TileSelection {
                tile_x: 99,
                tile_y: 0,
            })),
            PartialDecodeOptions::default().with_region(Some(Region {
                x: width,
                y: 0,
                width: 1,
                height: 1,
            })),
        ] {
            assert!(!refused_or_served_by_general_part1(bytes, &options));
        }
    }

    /// A layer-limited request is served, or refused as unsupported when the
    /// limit leaves a code-block with coding passes but no bytes.
    fn assert_layer_limit_served(bytes: &[u8], options: &PartialDecodeOptions) {
        if !refused_or_served_by_general_part1(bytes, options) {
            let result = decode_partial(bytes, options);
            assert!(
                matches!(result, Err(J2kError::Unsupported { .. })),
                "{options:?}: {result:?}"
            );
        }
    }

    /// The window of `whole`, an image-area decode, that a region decode
    /// with `component_info` and `info` describes.
    fn crop(whole: &Image, component_info: &[ComponentInfo], info: &ImageInfo) -> Image {
        let ImageData::Planes(planes) = &whole.data else {
            panic!("planar output expected");
        };
        let planes = planes
            .iter()
            .zip(&whole.component_info)
            .zip(component_info)
            .map(|((plane, full), part)| {
                let bytes = full.sample_format.bytes_per_sample();
                let stride = usize::try_from(full.width).unwrap() * bytes;
                let left = usize::try_from(part.x_origin - full.x_origin).unwrap() * bytes;
                let top = usize::try_from(part.y_origin - full.y_origin).unwrap();
                let length = usize::try_from(part.width).unwrap() * bytes;
                (0..usize::try_from(part.height).unwrap())
                    .flat_map(|row| {
                        let start = (top + row) * stride + left;
                        plane[start..start + length].iter().copied()
                    })
                    .collect()
            })
            .collect();
        Image {
            info: info.clone(),
            component_info: component_info.to_vec(),
            data: ImageData::Planes(planes),
        }
    }

    /// Whether the general Part 1 path serves `options` for `input`, which no
    /// other route serves. When it does, every route agrees: the image, its
    /// descriptions, the work plan and a caller-owned target. Descriptions
    /// and plans do not read packets, so they can succeed for a request whose
    /// decode is refused.
    pub(super) fn refused_or_served_by_general_part1(
        input: &[u8],
        options: &PartialDecodeOptions,
    ) -> bool {
        let Ok((image, route)) = decode_partial_with_route(input, options) else {
            assert!(decode_partial(input, options).is_err(), "{options:?}");
            return false;
        };
        assert_eq!(route, DecodeRoute::GeneralPart1, "{options:?}");
        assert_eq!(decode_partial(input, options).unwrap(), image);
        assert_eq!(decode_partial_info(input, options).unwrap(), image.info);
        if options.target_layout == ComponentLayout::Planar {
            assert_eq!(
                decode_partial_component_info(input, options).unwrap(),
                image.component_info
            );
        }
        let plan = plan_partial_decode_work(input, options).unwrap();
        assert_eq!(
            plan.evidence,
            PartialDecodePlanEvidence::TrueCodestreamPartialCandidate
        );
        assert!(!plan.full_image_full_resolution_fallback);
        assert_eq!(
            (
                plan.selected_resolution.width,
                plan.selected_resolution.height
            ),
            (image.info.width, image.info.height)
        );
        assert_eq!(
            plan.selected_components,
            image
                .component_info
                .iter()
                .map(|component| component.source_component.unwrap())
                .collect::<Vec<_>>()
        );
        assert!(!plan.selected_tiles.is_empty());
        // Caller-owned planes follow each component's own descriptor.
        assert_eq!(decode_partial_into_data(input, options, &image), image.data);
        true
    }

    /// Decode `options` into a caller-owned target shaped like `image`.
    pub(super) fn decode_partial_into_data(
        input: &[u8],
        options: &PartialDecodeOptions,
        image: &Image,
    ) -> ImageData {
        match &image.data {
            ImageData::Planes(planes) => {
                let mut buffers = planes
                    .iter()
                    .map(|plane| vec![0x5a; plane.len()])
                    .collect::<Vec<_>>();
                {
                    let mut views = buffers
                        .iter_mut()
                        .zip(&image.component_info)
                        .map(|(samples, component)| {
                            PlaneMut::new(
                                samples,
                                component.width,
                                component.height,
                                usize::try_from(component.width).unwrap()
                                    * component.sample_format.bytes_per_sample(),
                                component.sample_format,
                            )
                            .unwrap()
                        })
                        .collect::<Vec<_>>();
                    let mut target = ImageViewMut::Planar {
                        info: &image.info,
                        planes: &mut views,
                    };
                    decode_partial_into(input, &mut target, options).unwrap();
                }
                ImageData::Planes(buffers)
            }
            ImageData::Interleaved(samples) => {
                let mut buffer = vec![0x5a; samples.len()];
                let stride_bytes = samples.len() / usize::try_from(image.info.height).unwrap();
                {
                    let mut target = ImageViewMut::Interleaved {
                        info: &image.info,
                        samples: &mut buffer,
                        stride_bytes,
                    };
                    decode_partial_into(input, &mut target, options).unwrap();
                }
                ImageData::Interleaved(buffer)
            }
        }
    }

    #[test]
    fn general_part1_partial_requests_match_the_codestream_path() {
        use ComponentDomain::{Codestream, Image};
        for (spec, count) in [(fixture_spec(), 3_u16), (subsampled_irreversible_spec(), 4)] {
            let bytes = encode(&spec, &spec_components(&spec, usize::from(count)));
            let parsed = codestream::parse(&bytes).unwrap();
            let admission = codestream::plan_general_part1_codestream(&bytes, &parsed).unwrap();
            let last = count - 1;
            let mut cases = vec![
                (None, Image),
                (Some(vec![last, 0]), Image),
                (Some(vec![0]), Codestream),
            ];
            if last > 2 {
                cases.push((Some(vec![last, 0]), Codestream));
                cases.push((Some(vec![last]), Codestream));
            }
            for discard_levels in 0..=spec.decomposition_levels {
                for (selection, domain) in cases.clone() {
                    let options = PartialDecodeOptions::default()
                        .with_resolution(ResolutionLevel::Reduced { discard_levels })
                        .with_components(
                            selection
                                .clone()
                                .map_or(ComponentSelection::All, ComponentSelection::Indices),
                        )
                        .with_component_domain(domain);
                    let context = alloc::format!("{options:?}");
                    let (image, route) = decode_partial_with_route(&bytes, &options)
                        .unwrap_or_else(|error| panic!("{context}: {error}"));
                    assert_eq!(route, DecodeRoute::GeneralPart1, "{context}");
                    let indices = selection.unwrap_or_else(|| (0..count).collect());
                    let expected = codestream::decode_general_part1_request(
                        &bytes,
                        &parsed,
                        &admission,
                        codestream::GeneralPart1Request {
                            components: Some(&indices),
                            max_layers: None,
                            discard_levels,
                            before_component_transform: domain == Codestream,
                            region: None,
                        },
                    )
                    .unwrap();
                    assert_eq!(
                        (image.info.width, image.info.height),
                        (expected.width, expected.height),
                        "{context}"
                    );
                    assert_eq!(
                        image.data,
                        ImageData::Planes(
                            expected
                                .components
                                .into_iter()
                                .map(|component| component.samples)
                                .collect()
                        ),
                        "{context}"
                    );
                    assert_eq!(
                        decode_partial_info(&bytes, &options).unwrap(),
                        image.info,
                        "{context}"
                    );
                    assert_eq!(
                        decode_partial_component_info(&bytes, &options).unwrap(),
                        image.component_info,
                        "{context}"
                    );
                }
            }
            // The two domains coincide outside components zero to two.
            let outside = PartialDecodeOptions::default()
                .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 })
                .with_components(ComponentSelection::Indices(vec![last]));
            if last > 2 {
                assert_eq!(
                    decode_partial(&bytes, &outside).unwrap(),
                    decode_partial(&bytes, &outside.clone().with_component_domain(Codestream))
                        .unwrap()
                );
            }

            let beyond =
                PartialDecodeOptions::default().with_resolution(ResolutionLevel::Reduced {
                    discard_levels: spec.decomposition_levels + 1,
                });
            let mut refusals = vec![beyond];
            for selection in [
                ComponentSelection::All,
                ComponentSelection::Indices(vec![1]),
                ComponentSelection::Indices(vec![0, 2]),
            ] {
                refusals.push(
                    PartialDecodeOptions::default()
                        .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 })
                        .with_components(selection)
                        .with_component_domain(Codestream),
                );
            }
            for options in &refusals {
                for result in [
                    decode_partial(&bytes, options).map(drop),
                    decode_partial_info(&bytes, options).map(drop),
                    decode_partial_component_info(&bytes, options).map(drop),
                ] {
                    assert!(
                        refused_as(result.clone(), UnsupportedFeature::PartialDecodeMode),
                        "{options:?}: {result:?}"
                    );
                }
            }
            let component_zero = PartialDecodeOptions::default()
                .with_components(ComponentSelection::Indices(vec![0]))
                .with_component_domain(Codestream);
            for result in [
                prepare_part1_decode(&bytes, &component_zero).map(drop),
                decode_rendered_partial(&bytes, &component_zero).map(drop),
                decode_rendered_partial_info(&bytes, &component_zero).map(drop),
            ] {
                assert!(
                    refused_as(result.clone(), UnsupportedFeature::PartialDecodeMode),
                    "{result:?}"
                );
            }

            // Interleaved output needs one grid and sample format.
            let interleaved = PartialDecodeOptions::default()
                .with_resolution(ResolutionLevel::Reduced { discard_levels: 1 })
                .with_target_layout(ComponentLayout::Interleaved);
            if spec.sampling.iter().all(|sampling| *sampling == (1, 1)) {
                let image = decode_partial(&bytes, &interleaved).unwrap();
                assert_eq!(
                    decode_partial_info(&bytes, &interleaved).unwrap(),
                    image.info
                );
                let ImageData::Planes(planes) = decode_partial(
                    &bytes,
                    &interleaved
                        .clone()
                        .with_target_layout(ComponentLayout::Planar),
                )
                .unwrap()
                .data
                else {
                    panic!("planar output");
                };
                let expected = (0..planes[0].len())
                    .flat_map(|index| planes.iter().map(move |plane| plane[index]))
                    .collect::<Vec<_>>();
                assert_eq!(image.data, ImageData::Interleaved(expected));
            } else {
                for result in [
                    decode_partial(&bytes, &interleaved).map(drop),
                    decode_partial_info(&bytes, &interleaved).map(drop),
                ] {
                    assert!(
                        refused_as(result.clone(), UnsupportedFeature::ComponentLayout),
                        "{result:?}"
                    );
                }
            }
        }
    }

    /// A tile grid with tile-header COD, interleaved tile-parts and PPT.
    fn tiled_spec() -> SyntheticSpec {
        let mut spec = SyntheticSpec::new(29, 23);
        spec.image_origin = (3, 1);
        spec.tile_size = Some((12, 10));
        spec.tile_parts = 2;
        spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        spec.packet_headers = SyntheticPacketHeaders::Ppt;
        spec.component_transform = true;
        spec.layers = 2;
        spec.sop = true;
        let mut coding = SyntheticSpec::new(29, 23);
        coding.decomposition_levels = 1;
        coding.progression = codestream::ProgressionOrder::Rpcl;
        coding.component_transform = true;
        let mut entry = SyntheticTileOverride::new(4, coding);
        entry.cod = true;
        entry.qcd = true;
        spec.tile_overrides = vec![entry];
        spec
    }

    #[test]
    fn general_part1_decodes_tile_grids_with_tile_header_markers() {
        let spec = tiled_spec();
        let components = spec_components(&spec, 3);
        let bytes = encode(&spec, &components);
        assert!(!codestream::is_algorithmic_baseline_profile(&bytes));
        let parsed = codestream::parse(&bytes).unwrap();
        assert!(!codestream::is_general_part1_profile(&parsed));
        assert!(codestream::is_general_part1_codestream(&bytes, &parsed));
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_eq!(metadata.support, SupportStatus::Supported);

        let planes = components
            .iter()
            .map(|component| component.samples.iter().map(|value| *value as u8).collect())
            .collect::<Vec<Vec<u8>>>();
        let image = decode(&bytes, &component_options(ComponentLayout::Planar)).unwrap();
        assert_eq!(image.data, ImageData::Planes(planes.clone()));
        let selected = component_options(ComponentLayout::Planar)
            .with_requested_components(ComponentSelection::Indices(vec![1]));
        let image = decode(&bytes, &selected).unwrap();
        assert_eq!(image.data, ImageData::Planes(vec![planes[1].clone()]));
        assert_general_partial_service(&bytes);
    }

    #[test]
    fn general_part1_decodes_tile_components_without_samples() {
        // One-column tiles at odd x leave component 1 (separation 2) with
        // no samples in every other tile, and the whole tile with none when
        // component 0 shares that separation (B-12, B-16), with PPM.
        for sampling in [vec![(1, 1), (2, 1)], vec![(2, 1), (2, 2)]] {
            let mut spec = SyntheticSpec::new(13, 11);
            spec.image_origin = (1, 1);
            spec.tile_origin = (1, 0);
            spec.tile_size = Some((1, 4));
            spec.decomposition_levels = 1;
            spec.layers = 2;
            spec.packet_headers = SyntheticPacketHeaders::Ppm;
            spec.sampling = sampling;
            let components = spec_components(&spec, 2);
            let bytes = encode(&spec, &components);
            let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
            assert_eq!(metadata.support, SupportStatus::Supported);

            let options = component_options(ComponentLayout::Planar);
            let shape = decode_shape(&bytes, &options).unwrap();
            assert_eq!((shape.width, shape.height), (13, 11));
            let image = decode(&bytes, &options).unwrap();
            let planes = components
                .iter()
                .map(|component| component.samples.iter().map(|value| *value as u8).collect())
                .collect::<Vec<Vec<u8>>>();
            assert_eq!(image.data, ImageData::Planes(planes));
            assert_general_partial_service(&bytes);
        }
    }

    #[test]
    fn irreversible_transform_without_quantisation_is_not_reported_supported() {
        // A 5-3 codestream whose COD is patched to 9-7 keeps its
        // no-quantisation QCD, which the 9-7 path cannot dequantise.
        let (mut bytes, _) = fixture();
        let parsed = codestream::parse(&bytes).unwrap();
        let cod = parsed
            .markers
            .iter()
            .find(|segment| segment.marker == codestream::Marker::Cod)
            .unwrap()
            .offset;
        bytes[cod + 13] = 0;
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        assert_ne!(metadata.support, SupportStatus::Supported);
        assert!(matches!(
            decode(&bytes, &component_options(ComponentLayout::Planar)),
            Err(J2kError::Unsupported { .. })
        ));
    }

    /// The general path decodes the HT fixtures of the native HTJ2K routes to
    /// what those routes return. A quality-layer limit equal to the declared
    /// layer count selects every packet, so it leaves the image unchanged,
    /// but the native partial routes decline it and the general path serves
    /// it instead. Where the two component domains differ, the native routes
    /// return component 0 before the inverse component transformation, so the
    /// general request names that domain. The reduced ROI fixture is left out:
    /// its native route reconstructs region-of-interest coefficients with a
    /// zero reconstruction parameter where the general path uses one half,
    /// both values the decoder may choose (ISO/IEC 15444-1:2024 E.1.1.2,
    /// PDF page 130).
    #[test]
    fn general_ht_decode_matches_native_ht_routes() {
        let fixtures = [
            codestream::encode_htj2k_tile_window_test_fixture(3, false).unwrap(),
            codestream::encode_htj2k_six_level_reduced_component_test_fixture(65, 97).unwrap(),
            codestream::encode_htj2k_scalar_derived_reduced_component_test_fixture(65, 97).unwrap(),
            codestream::encode_htj2k_heterogeneous_reduced_component_test_fixture(65, 97).unwrap(),
            codestream::encode_htj2k_irreversible_reduced_component_test_fixture().unwrap(),
        ];
        for (index, bytes) in fixtures.iter().enumerate() {
            let mut compared = 0;
            let layers = codestream::parse(bytes)
                .unwrap()
                .coding_style
                .unwrap()
                .layers;
            let domain = if component_domains_differ(bytes, &ComponentSelection::Indices(vec![0]))
                .unwrap()
            {
                ComponentDomain::Codestream
            } else {
                ComponentDomain::Image
            };
            for resolution in (0..=6).map(|discard_levels| match discard_levels {
                0 => ResolutionLevel::Full,
                _ => ResolutionLevel::Reduced { discard_levels },
            }) {
                for region in [
                    None,
                    Some(Region {
                        x: 0,
                        y: 0,
                        width: 17,
                        height: 19,
                    }),
                ] {
                    let native = PartialDecodeOptions {
                        region,
                        resolution,
                        components: ComponentSelection::Indices(vec![0]),
                        ..PartialDecodeOptions::default()
                    };
                    let Ok((expected, DecodeRoute::ProfileScoped)) =
                        decode_partial_routed(bytes, &native)
                    else {
                        continue;
                    };
                    let general = native
                        .clone()
                        .with_max_quality_layers(Some(layers))
                        .with_component_domain(domain);
                    let (actual, route) = decode_partial_routed(bytes, &general).unwrap();
                    assert_eq!(route, DecodeRoute::GeneralPart1);
                    assert_eq!(actual, expected, "fixture {index}");
                    compared += 1;
                }
            }
            assert!(compared > 0, "fixture {index}");
        }

        // The high-component route serves component 0 of the whole image,
        // before the inverse component transformation.
        let bytes = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
        assert!(component_domains_differ(&bytes, &ComponentSelection::Indices(vec![0])).unwrap());
        let native = DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        };
        let (expected, route) = decode_with_route(&bytes, &native).unwrap();
        assert_eq!(route, DecodeRoute::AlgorithmicHtj2k);
        let general = PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![0]),
            ..PartialDecodeOptions::default()
        }
        .with_component_domain(ComponentDomain::Codestream)
        .with_max_quality_layers(Some(1));
        let (actual, route) = decode_partial_routed(&bytes, &general).unwrap();
        assert_eq!(route, DecodeRoute::GeneralPart1);
        assert_eq!(actual.data, expected.data);
    }
}
