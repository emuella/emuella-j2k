//! Public behaviour of HT component-zero windows on the fixtures of the
//! retired HT ROI and tile window route: metadata, descriptors, owned and
//! caller-owned output agree, failures leave caller storage unchanged, and
//! malformed packets that a request reads, and contradictory signalling,
//! stay refused. The general Part 1 path serves these windows.
use super::*;

#[test]
fn ht_tile_window_public_routes_preserve_native_metadata_and_atomicity() {
    let bytes = codestream::encode_htj2k_tile_window_test_fixture(3, false).unwrap();
    let request = PartialDecodeOptions {
        region: Some(Region {
            x: 3,
            y: 5,
            width: 17,
            height: 19,
        }),
        components: ComponentSelection::Indices(vec![0]),
        target_layout: ComponentLayout::Planar,
        ..PartialDecodeOptions::default()
    };
    let info = decode_partial_info(&bytes, &request).unwrap();
    let image = decode_partial(&bytes, &request).unwrap();
    assert_eq!(image.info, info);
    assert_eq!(
        image.component_info,
        decode_partial_component_info(&bytes, &request).unwrap()
    );
    assert_eq!(
        info.sample_format,
        SampleFormat::with_byte_order(12, true, Some(SampleEndian::Little)).unwrap()
    );
    let ImageData::Planes(expected) = image.data else {
        panic!("planar")
    };
    let write = |input: &[u8], options: &PartialDecodeOptions, caller: &mut [u8]| {
        let mut planes = [PlaneMut::new(caller, 17, 19, 40, info.sample_format).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_partial_into(input, &mut target, options)
    };
    let mut caller = vec![0xa6; 40 * 19];
    write(&bytes, &request, &mut caller).unwrap();
    for (row, pixels) in expected[0].as_chunks::<34>().0.iter().enumerate() {
        assert_eq!(&caller[row * 40..row * 40 + 34], pixels);
        assert!(
            caller[row * 40 + 34..(row + 1) * 40]
                .iter()
                .all(|b| *b == 0xa6)
        );
    }
    let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
    // The general Part 1 path decodes the whole codestream in component
    // mode, so support classification reports it as supported.
    assert!(matches!(metadata.support, SupportStatus::Supported));
    let mut jph = Vec::new();
    write_jph_encode_output(metadata.image.as_ref().unwrap(), &bytes, &mut jph).unwrap();
    let mut rejected = vec![(jph, request.clone())];
    for options in [
        PartialDecodeOptions {
            components: ComponentSelection::All,
            ..request.clone()
        },
        PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..request.clone()
        },
        PartialDecodeOptions {
            max_quality_layers: Some(1),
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
                x: 31,
                y: 0,
                width: 17,
                height: 19,
            }),
            ..request.clone()
        },
    ] {
        rejected.push((bytes.clone(), options));
    }
    let c = codestream::parse(&bytes).unwrap();
    let last = c.tiles.iter().find(|p| p.tile_index == 2).unwrap();
    let mut malformed = bytes.clone();
    malformed[last.payload_offset.unwrap() + last.payload_len.unwrap() - 1] = 0xff;
    rejected.push((malformed.clone(), request.clone()));
    let mut entropy = bytes.clone();
    let first = c.tiles[0].payload_offset.unwrap();
    let body = first
        + bytes[first..]
            .windows(2)
            .position(|w| w == [0xff, 0x92])
            .unwrap()
        + 2;
    let next = body
        + bytes[body..]
            .windows(2)
            .position(|w| w == [0xff, 0x91])
            .unwrap();
    entropy[next - 2..next].copy_from_slice(&[0xff, 0xff]);
    assert!(decode_partial_info(&entropy, &request).is_ok());
    assert!(decode_partial(&entropy, &request).is_err());
    let mut caller = vec![0xa6; 40 * 19];
    assert!(write(&entropy, &request, &mut caller).is_err());
    assert!(caller.iter().all(|b| *b == 0xa6));
    // The general Part 1 path serves some raw codestream neighbours that the
    // retired native route declined; every other neighbour stays refused.
    let mut served = Vec::new();
    for (index, (input, options)) in rejected.into_iter().enumerate() {
        if crate::general_part1_serves_partial(&input, &options) {
            served.push(index);
            continue;
        }
        assert!(decode_partial_info(&input, &options).is_err());
        assert!(decode_partial_component_info(&input, &options).is_err());
        assert!(decode_partial(&input, &options).is_err());
        caller.fill(0xa6);
        assert!(write(&input, &options, &mut caller).is_err());
        assert!(caller.iter().all(|b| *b == 0xa6));
    }
    // The general path reads the packets of only the tiles a window
    // intersects, so a malformed packet in tile two no longer refuses a
    // window inside tile zero (index 6), as the retired native route did. A
    // request that reads tile two stays refused.
    assert_eq!(served, [1, 2, 3, 5, 6]);
    let whole = PartialDecodeOptions {
        region: None,
        ..request.clone()
    };
    assert!(decode_partial_info(&malformed, &whole).is_ok());
    assert!(decode_partial(&malformed, &whole).is_err());
    let invalid = codestream::encode_htj2k_tile_window_test_fixture(3, true).unwrap();
    assert!(matches!(
        inspect(&invalid, &InspectOptions::default()),
        Err(J2kError::InvalidInput { .. })
    ));
    for x in [3, 31] {
        let options = PartialDecodeOptions {
            region: Some(Region {
                x,
                y: 5,
                width: 17,
                height: 19,
            }),
            ..request.clone()
        };
        assert!(matches!(
            decode_partial_info(&invalid, &options),
            Err(J2kError::InvalidInput { .. })
        ));
        assert!(matches!(
            decode_partial_component_info(&invalid, &options),
            Err(J2kError::InvalidInput { .. })
        ));
        assert!(matches!(
            decode_partial(&invalid, &options),
            Err(J2kError::InvalidInput { .. })
        ));
        caller.fill(0xa6);
        assert!(matches!(
            write(&invalid, &options, &mut caller),
            Err(J2kError::InvalidInput { .. })
        ));
        assert!(caller.iter().all(|b| *b == 0xa6));
    }
}

#[test]
fn ht_roi_singleht_invalidity_precedes_native_bounds_and_window_admission() {
    // Project-authored multiple-set packets, with the bounded ROI marker
    // topology. The SINGLEHT declaration deliberately contradicts them.
    let mut bytes =
        codestream::encode_htj2k_one_decomp_two_layer_multiple_set_test_fixture().unwrap();
    let at = |input: &[u8], marker| {
        codestream::parse(input)
            .unwrap()
            .markers
            .iter()
            .find(|m| m.marker == marker)
            .unwrap()
            .offset
    };
    let cap = at(&bytes, codestream::Marker::Cap);
    bytes[cap + 8] = 0x18;
    let siz = at(&bytes, codestream::Marker::Siz);
    bytes[siz + 22..siz + 26].copy_from_slice(&128_u32.to_be_bytes());
    bytes[siz + 26..siz + 30].copy_from_slice(&128_u32.to_be_bytes());
    let cod = at(&bytes, codestream::Marker::Cod);
    bytes[cod + 2..cod + 4].copy_from_slice(&14_u16.to_be_bytes());
    bytes[cod + 4] = 1;
    bytes[cod + 5] = 3;
    bytes.splice(cod + 14..cod + 14, [0x77, 0x88]);
    let sot = at(&bytes, codestream::Marker::Sot);
    bytes.splice(sot..sot, [0xff, 0x5f, 0, 9, 0, 0, 0, 2, 33, 255, 0]);
    let sot = at(&bytes, codestream::Marker::Sot);
    let len = u32::from_be_bytes(bytes[sot + 6..sot + 10].try_into().unwrap());
    bytes[sot + 6..sot + 10].copy_from_slice(&(len + 7).to_be_bytes());
    bytes.splice(sot + 12..sot + 12, [0xff, 0x5e, 0, 5, 0, 0, 7]);
    let format = SampleFormat::with_byte_order(8, false, None).unwrap();
    let info = ImageInfo::new(
        8,
        8,
        1,
        format,
        ColorModel::Unknown,
        ComponentLayout::Planar,
    )
    .unwrap();
    for bound in [10, 11] {
        bytes[cap + 9] = bound; // Cleanup magnitude bounds eighteen/nineteen.
        for x in [0, 127] {
            let request = PartialDecodeOptions {
                region: Some(Region {
                    x,
                    y: 0,
                    width: 8,
                    height: 8,
                }),
                components: ComponentSelection::Indices(vec![0]),
                target_layout: ComponentLayout::Planar,
                ..PartialDecodeOptions::default()
            };
            assert!(matches!(
                inspect(&bytes, &InspectOptions::default()),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial_info(&bytes, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial_component_info(&bytes, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            assert!(matches!(
                decode_partial(&bytes, &request),
                Err(J2kError::InvalidInput { .. })
            ));
            let mut caller = vec![0xa6; 64];
            {
                let mut planes = [PlaneMut::new(&mut caller, 8, 8, 8, format).unwrap()];
                let mut target = ImageViewMut::Planar {
                    info: &info,
                    planes: &mut planes,
                };
                assert!(matches!(
                    decode_partial_into(&bytes, &mut target, &request),
                    Err(J2kError::InvalidInput { .. })
                ));
            }
            assert!(caller.iter().all(|b| *b == 0xa6));
        }
    }
}

#[test]
fn ht_roi_public_metadata_executor_container_and_atomicity_agree() {
    let bytes = codestream::encode_htj2k_roi_window_test_fixture(259, 263, 4, true, 7, 4).unwrap();
    let request = PartialDecodeOptions {
        region: Some(Region {
            x: 3,
            y: 5,
            width: 17,
            height: 19,
        }),
        components: ComponentSelection::Indices(vec![0]),
        target_layout: ComponentLayout::Planar,
        ..PartialDecodeOptions::default()
    };
    let info = decode_partial_info(&bytes, &request).unwrap();
    let owned = decode_partial(&bytes, &request).unwrap();
    assert_eq!(owned.info, info);
    assert_eq!(
        decode_partial_component_info(&bytes, &request).unwrap(),
        owned.component_info
    );
    assert_eq!(
        info.sample_format,
        SampleFormat::with_byte_order(4, true, None).unwrap()
    );
    let ImageData::Planes(expected) = owned.data else {
        panic!("planar");
    };
    let mut caller = vec![0xa6; 23 * 19];
    {
        let mut planes = [PlaneMut::new(&mut caller, 17, 19, 23, info.sample_format).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        decode_partial_into(&bytes, &mut target, &request).unwrap();
    }
    for (row, pixels) in expected[0].as_chunks::<17>().0.iter().enumerate() {
        assert_eq!(&caller[row * 23..row * 23 + 17], pixels);
        assert!(
            caller[row * 23 + 17..(row + 1) * 23]
                .iter()
                .all(|b| *b == 0xa6)
        );
    }
    let metadata = inspect(&bytes, &InspectOptions::default()).unwrap();
    // The general Part 1 path decodes the whole codestream in component
    // mode, so support classification reports it as supported. The
    // general presentation does not apply its nonzero registration.
    assert!(matches!(metadata.support, SupportStatus::Supported));
    assert!(matches!(
        super::decode(&bytes, &DecodeOptions::default()),
        Err(J2kError::Unsupported {
            feature: UnsupportedFeature::ComponentLayout,
            ..
        })
    ));
    let mut rejects = Vec::new();
    let mut jph = Vec::new();
    write_jph_encode_output(metadata.image.as_ref().unwrap(), &bytes, &mut jph).unwrap();
    rejects.push((jph, request.clone()));
    let parsed = codestream::parse(&bytes).unwrap();
    let tile = parsed
        .tiles
        .iter()
        .rfind(|p| p.tile_part_index == 0)
        .unwrap();
    let mut late = bytes.clone();
    late[tile.payload_offset.unwrap() + tile.payload_len.unwrap() - 1] = 0xff;
    rejects.push((late.clone(), request.clone()));
    // Corrupt entropy after legal packet preparation: caller publication
    // must remain atomic even when metadata preparation succeeds.
    let tile = parsed.tiles[0];
    let mut entropy = bytes.clone();
    let start = tile.payload_offset.unwrap();
    let end = start + tile.payload_len.unwrap();
    // The first packet's EPH locates its synthetic body.
    let body = start
        + bytes[start..end]
            .windows(2)
            .position(|p| p == [0xff, 0x92])
            .unwrap()
        + 2;
    let next_packet = body
        + bytes[body..end]
            .windows(2)
            .position(|p| p == [0xff, 0x91])
            .unwrap();
    entropy[next_packet - 2..next_packet].copy_from_slice(&[0xff, 0xff]);
    assert!(decode_partial_info(&entropy, &request).is_ok());
    assert!(decode_partial(&entropy, &request).is_err());
    let mut untouched = vec![0xa6; 23 * 19];
    {
        let mut planes = [PlaneMut::new(&mut untouched, 17, 19, 23, info.sample_format).unwrap()];
        let mut target = ImageViewMut::Planar {
            info: &info,
            planes: &mut planes,
        };
        assert!(decode_partial_into(&entropy, &mut target, &request).is_err());
    }
    assert!(untouched.iter().all(|b| *b == 0xa6));
    // Neighbouring request shapes of the retired native window route.
    for changed in [
        PartialDecodeOptions {
            resolution: ResolutionLevel::Reduced { discard_levels: 1 },
            ..request.clone()
        },
        PartialDecodeOptions {
            components: ComponentSelection::All,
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
            region: Some(Region {
                x: 127,
                y: 0,
                width: 17,
                height: 19,
            }),
            ..request.clone()
        },
    ] {
        rejects.push((bytes.clone(), changed));
    }
    // The general Part 1 path serves some raw codestream neighbours that the
    // retired native route declined; every other neighbour stays refused.
    let mut served = Vec::new();
    for (index, (input, options)) in rejects.into_iter().enumerate() {
        if crate::general_part1_serves_partial(&input, &options) {
            served.push(index);
            continue;
        }
        assert!(decode_partial_info(&input, &options).is_err());
        assert!(decode_partial_component_info(&input, &options).is_err());
        assert!(decode_partial(&input, &options).is_err());
        // Into chooses layout from its target; skip the interleaved option
        // here because the planar target deliberately overrides it.
        if options.target_layout == ComponentLayout::Interleaved {
            continue;
        }
        let mut caller = vec![0xa6; 23 * 19];
        {
            let mut planes = [PlaneMut::new(&mut caller, 17, 19, 23, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(decode_partial_into(&input, &mut target, &options).is_err());
        }
        assert!(caller.iter().all(|b| *b == 0xa6));
    }
    // The general path reads the packets of only the tiles a window
    // intersects, so a malformed packet in the last tile no longer refuses a
    // window inside tile zero (index 1), as the retired native route did. A
    // request that reads the last tile stays refused.
    assert_eq!(served, [1, 2, 3, 4, 5, 6]);
    let whole = PartialDecodeOptions {
        region: None,
        ..request.clone()
    };
    assert!(decode_partial(&late, &whole).is_err());
}
