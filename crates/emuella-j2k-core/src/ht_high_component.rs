//! The high-component HT admission. The retired high-component route served
//! component zero before the inverse RCT; the domain adapter now serves each
//! request that its admission predicate admits on the general Part 1 path.
use super::*;

/// Whether the high-component admission admits a full-decode request.
pub(super) fn admits(input: &[u8], options: &DecodeOptions) -> Result<bool> {
    if !input.starts_with(&[0xff, 0x4f])
        || !part1_component_zero::is_component_zero_request(options)
    {
        return Ok(false);
    }
    codestream::admit_htj2k_high_component_decode(input).map_err(map_codestream_error)
}

/// Component zero before the inverse RCT, from the domain adapter, for a
/// request that the high-component admission admits.
pub(super) fn decode(
    input: &[u8],
    options: &DecodeOptions,
    stop: Option<&AtomicBool>,
) -> Result<Option<Image>> {
    if !admits(input, options)? {
        return Ok(None);
    }
    decode_component_zero_through_domain_adapter(input, options, stop).map(Some)
}

pub(super) fn shape(
    input: &[u8],
    metadata: &Metadata,
    options: &DecodeOptions,
) -> Result<Option<DecodeShape>> {
    if !admits(input, options)? {
        return Ok(None);
    }
    let mut shape = decode_shape_from_metadata(metadata, options)?;
    shape.color_model = ColorModel::Unknown;
    Ok(Some(shape))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> DecodeOptions {
        DecodeOptions {
            mode: DecodeMode::Components,
            requested_components: ComponentSelection::Indices(vec![0]),
            target_layout: ComponentLayout::Planar,
            ..DecodeOptions::default()
        }
    }

    /// Component zero before the inverse component transformation, with a
    /// one-layer limit that the fixtures' single layer leaves without
    /// effect. Without the limit, the domain adapter serves this request;
    /// with it, the general path does.
    fn codestream_domain_request() -> PartialDecodeOptions {
        PartialDecodeOptions {
            components: ComponentSelection::Indices(vec![0]),
            component_domain: ComponentDomain::Codestream,
            target_layout: ComponentLayout::Planar,
            max_quality_layers: Some(1),
            ..PartialDecodeOptions::default()
        }
    }

    /// The logical value of every sample of a planar decode, plane by plane.
    fn logical_planes(image: &Image) -> Vec<Vec<i64>> {
        let format = image.info.sample_format;
        let ImageData::Planes(planes) = &image.data else {
            panic!("planar");
        };
        let bytes = usize::from(format.bits_per_sample).div_ceil(8);
        planes
            .iter()
            .map(|plane| {
                plane
                    .chunks_exact(bytes)
                    .map(|sample| {
                        let raw = match (bytes, format.byte_order) {
                            (1, _) => u64::from(sample[0]),
                            (2, Some(SampleEndian::Little)) => {
                                u64::from(u16::from_le_bytes([sample[0], sample[1]]))
                            }
                            (2, Some(SampleEndian::Big)) => {
                                u64::from(u16::from_be_bytes([sample[0], sample[1]]))
                            }
                            other => panic!("unexpected storage {other:?}"),
                        };
                        let storage_bits = 8 * bytes as u32;
                        if format.signed {
                            ((raw << (64 - storage_bits)) as i64) >> (64 - storage_bits)
                        } else {
                            raw as i64
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn native_component_zero_is_the_forward_rct_of_the_general_image_components() {
        for (width, height, components, bits, signed) in [
            (17, 29, 257, 8, false),
            (64, 64, 4, 8, false),
            (33, 17, 100, 8, false),
            (64, 64, 257, 8, false),
            (17, 29, 257, 12, true),
            (17, 29, 257, 16, false),
            (17, 29, 257, 16, true),
        ] {
            let case = (width, height, components, bits, signed);
            let bytes = codestream::encode_htj2k_high_component_precision_test_fixture(
                width, height, components, bits, signed,
            )
            .unwrap();
            let (native, route) = crate::decode_with_route(&bytes, &request()).unwrap();
            assert_eq!(
                route,
                crate::DecodeRoute::GeneralPart1DomainAdapter,
                "{case:?}"
            );
            // Bit-equal to the general path in the codestream domain.
            let (general, route) =
                crate::decode_partial_with_route(&bytes, &codestream_domain_request()).unwrap();
            assert_eq!(route, crate::DecodeRoute::GeneralPart1, "{case:?}");
            assert_eq!(general.data, native.data, "{case:?}");
            // The forward RCT (ISO/IEC 15444-1:2024 G.2.1, page 154) of the
            // general image-domain components 0 to 2 reproduces it.
            let image = crate::decode_partial_general_part1(
                &bytes,
                &PartialDecodeOptions {
                    components: ComponentSelection::Indices(vec![0, 1, 2]),
                    component_domain: ComponentDomain::Image,
                    target_layout: ComponentLayout::Planar,
                    ..PartialDecodeOptions::default()
                },
            )
            .unwrap();
            let rgb = logical_planes(&image);
            assert_eq!(rgb.len(), 3, "{case:?}");
            let luma = (0..rgb[0].len())
                .map(|n| (rgb[0][n] + 2 * rgb[1][n] + rgb[2][n]).div_euclid(4))
                .collect::<Vec<_>>();
            let native = logical_planes(&native);
            assert_eq!(native, [luma.clone()], "{case:?}");
            assert_ne!(rgb[0], luma, "{case:?}: the transform is not the identity");
        }
    }

    #[test]
    fn high_component_public_metadata_execution_and_atomicity_agree() {
        let bytes = codestream::encode_htj2k_high_component_test_fixture(17, 29, 257).unwrap();
        let options = request();
        let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
        // The general Part 1 path decodes the whole codestream in component
        // mode, so support classification reports it as supported.
        assert!(matches!(metadata.support, SupportStatus::Supported));
        let shape = decode_shape(&bytes, &options).unwrap();
        assert_eq!(
            (shape.codestream_components, shape.output_components),
            (257, 1)
        );
        let info = shape.image_info().unwrap();
        let image = super::super::decode(&bytes, &options).unwrap();
        assert_eq!(image.info, info);
        assert_eq!(image.component_info.len(), 1);
        assert_eq!(image.component_info[0].source_component, Some(0));
        let with_workspace =
            decode_htj2k_with_workspace(&bytes, &options, &mut Htj2kDecodeWorkspace::new())
                .unwrap()
                .unwrap();
        assert_eq!(with_workspace, image);
        let ImageData::Planes(expected) = image.data else {
            panic!("planar");
        };
        let mut caller = vec![0xa6; 23 * 29];
        {
            let mut planes = [PlaneMut::new(&mut caller, 17, 29, 23, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            decode_into(&bytes, &mut target, &options).unwrap();
        }
        for (r, row) in expected[0].as_chunks::<17>().0.iter().enumerate() {
            assert_eq!(&caller[r * 23..r * 23 + 17], row);
            assert!(caller[r * 23 + 17..(r + 1) * 23].iter().all(|b| *b == 0xa6));
        }
        let mut rejects = Vec::new();
        for resolution in [
            ResolutionLevel::Full,
            ResolutionLevel::Reduced { discard_levels: 1 },
        ] {
            let partial = PartialDecodeOptions {
                components: ComponentSelection::Indices(vec![0]),
                resolution,
                ..PartialDecodeOptions::default()
            };
            // The general Part 1 path serves single-component partial
            // requests that the high-component admission declines.
            assert!(crate::general_part1_serves_partial(&bytes, &partial));
        }
        let mut served = Vec::new();
        for (index, other) in [
            DecodeOptions::default(),
            DecodeOptions {
                requested_components: ComponentSelection::Indices(vec![256]),
                ..options.clone()
            },
            DecodeOptions {
                max_quality_layers: Some(1),
                ..options.clone()
            },
            DecodeOptions {
                target_layout: ComponentLayout::Interleaved,
                ..options.clone()
            },
            DecodeOptions {
                allow_best_effort_backend_decode: true,
                ..options.clone()
            },
        ]
        .into_iter()
        .enumerate()
        {
            // The general Part 1 path serves some component-mode neighbours,
            // including a whole-image quality-layer limit, which the native
            // route refuses.
            if crate::general_part1_serves_decode(&bytes, &other) {
                served.push(index);
                continue;
            }
            assert!(decode_shape(&bytes, &other).is_err());
            assert!(super::super::decode(&bytes, &other).is_err());
        }
        assert_eq!(served, [1, 2, 3]);
        let wrap = |codestream: &[u8]| {
            let mut jph = Vec::new();
            write_jph_encode_output(metadata.image.as_ref().unwrap(), codestream, &mut jph)
                .unwrap();
            jph
        };
        // Issue #191 is a component-domain difference, not a disagreement.
        // The domain adapter returns component zero before the inverse RCT,
        // in the codestream domain. Asked for that domain, the general path
        // returns the same samples bit for bit.
        let (native, route) = crate::decode_with_route(&bytes, &options).unwrap();
        assert_eq!(route, crate::DecodeRoute::GeneralPart1DomainAdapter);
        assert_eq!(native.data, ImageData::Planes(expected.clone()));
        let (general, route) =
            crate::decode_partial_with_route(&bytes, &codestream_domain_request()).unwrap();
        assert_eq!(route, crate::DecodeRoute::GeneralPart1);
        assert_eq!(general.data, native.data);
        // Forced onto the general path, without the layer limit, too.
        let forced = crate::decode_partial_general_part1(
            &bytes,
            &PartialDecodeOptions {
                max_quality_layers: None,
                ..codestream_domain_request()
            },
        )
        .unwrap();
        assert_eq!(forced.data, native.data);
        // In the image domain, after the inverse RCT, the domain adapter serves
        // raw codestreams only. The general path decodes the JPH wrapper in
        // component mode to the image-domain samples it gives for the raw
        // codestream.
        let (wrapped, route) = crate::decode_with_route(&wrap(&bytes), &options).unwrap();
        assert_eq!(route, crate::DecodeRoute::GeneralPart1);
        assert_eq!(wrapped.info, info);
        let interleaved = DecodeOptions {
            target_layout: ComponentLayout::Interleaved,
            ..options.clone()
        };
        let (general, route) = crate::decode_with_route(&bytes, &interleaved).unwrap();
        assert_eq!(route, crate::DecodeRoute::GeneralPart1);
        let (ImageData::Planes(planes), ImageData::Interleaved(samples)) =
            (&wrapped.data, &general.data)
        else {
            panic!("layouts");
        };
        assert_eq!(planes.as_slice(), [samples.clone()]);
        assert_ne!(
            planes, &expected,
            "the image-domain component zero differs from the codestream-domain one"
        );
        let parsed = codestream::parse(&bytes).unwrap();
        let qcc = parsed
            .markers
            .iter()
            .rfind(|m| m.marker == codestream::Marker::Qcc)
            .unwrap();
        let mut quantiser = bytes.clone();
        quantiser[qcc.data_offset + 2] = 3;
        rejects.push(quantiser.clone());
        let mut late = bytes.clone();
        late.remove(
            parsed.tiles[0].payload_offset.unwrap() + parsed.tiles[0].payload_len.unwrap() - 1,
        );
        let sot = parsed
            .markers
            .iter()
            .find(|m| m.marker == codestream::Marker::Sot)
            .unwrap()
            .data_offset;
        let length = u32::from_be_bytes(bytes[sot + 2..sot + 6].try_into().unwrap()) - 1;
        late[sot + 2..sot + 6].copy_from_slice(&length.to_be_bytes());
        // Damaged codestreams fail closed whether raw or wrapped.
        let wrapped = [wrap(&quantiser), wrap(&late)];
        rejects.push(late);
        let raw_rejects = rejects.len();
        rejects.extend(wrapped);
        for (index, bad) in rejects.into_iter().enumerate() {
            // The wrapped late truncation passes the header-only shape and
            // fails at decode; every other damaged input fails at both.
            assert_eq!(
                decode_shape(&bad, &options).is_ok(),
                index == raw_rejects + 1
            );
            assert!(super::super::decode(&bad, &options).is_err());
            let mut untouched = vec![0xa6; 23 * 29];
            {
                let mut planes =
                    [PlaneMut::new(&mut untouched, 17, 29, 23, info.sample_format).unwrap()];
                let mut target = ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                };
                assert!(decode_into(&bad, &mut target, &options).is_err());
            }
            assert!(untouched.iter().all(|b| *b == 0xa6));
        }
        let entropy =
            codestream::encode_htj2k_high_component_entropy_failure_test_fixture().unwrap();
        let info = decode_shape(&entropy, &options)
            .unwrap()
            .image_info()
            .unwrap();
        assert!(super::super::decode(&entropy, &options).is_err());
        let mut untouched = [0xa6; 3];
        {
            let mut planes = [PlaneMut::new(&mut untouched, 1, 1, 3, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_into(&entropy, &mut target, &options).is_err());
        }
        assert_eq!(untouched, [0xa6; 3]);
    }

    #[test]
    fn high_component_singleht_invalidity_has_public_route_parity() {
        let bytes = codestream::encode_htj2k_high_component_multiple_set_test_fixture().unwrap();
        let p = codestream::parse(&bytes).unwrap();
        let cap = p
            .markers
            .iter()
            .find(|m| m.marker == codestream::Marker::Cap)
            .unwrap()
            .data_offset;
        let rgn = p
            .markers
            .iter()
            .find(|m| m.marker == codestream::Marker::Rgn)
            .unwrap()
            .data_offset;
        let qcc = p
            .markers
            .iter()
            .rfind(|m| m.marker == codestream::Marker::Qcc)
            .unwrap()
            .data_offset;
        let valid = codestream::encode_htj2k_high_component_test_fixture(1, 1, 257).unwrap();
        let info = decode_shape(&valid, &request())
            .unwrap()
            .image_info()
            .unwrap();
        for (ccap, shift, exponent) in [
            (0x100a_u16, 3, 8),
            (0x100b, 3, 8),
            (0x100a, 21, 8),
            (0x100a, 22, 8),
            (0x100a, 37, 8),
            (0x100a, 3, 31),
            (0x100a, 37, 31),
        ] {
            let mut bad = bytes.clone();
            bad[cap + 4..cap + 6].copy_from_slice(&ccap.to_be_bytes());
            bad[rgn + 3] = shift;
            bad[qcc + 3] = exponent << 3;
            for result in [
                inspect(&bad, &InspectOptions::default()).map(|_| ()),
                decode_shape(&bad, &request()).map(|_| ()),
                super::super::decode(&bad, &request()).map(|_| ()),
                decode_htj2k_with_workspace(&bad, &request(), &mut Htj2kDecodeWorkspace::new())
                    .map(|_| ()),
            ] {
                assert!(
                    matches!(result, Err(J2kError::InvalidInput { .. })),
                    "{result:?}"
                );
            }
            let mut untouched = [0xa6; 3];
            {
                let mut planes =
                    [PlaneMut::new(&mut untouched, 1, 1, 3, info.sample_format).unwrap()];
                let mut target = ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                };
                assert!(matches!(
                    decode_into(&bad, &mut target, &request()),
                    Err(J2kError::InvalidInput { .. })
                ));
            }
            assert_eq!(untouched, [0xa6; 3]);
        }
    }
}
