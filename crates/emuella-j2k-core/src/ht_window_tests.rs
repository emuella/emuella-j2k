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

/// What the general Part 1 path makes of a malformed neighbour of the HT ROI
/// window fixture.
#[derive(Clone, Copy, Debug)]
enum WindowNeighbour {
    /// Its header is refused: inspection and every partial request fail as
    /// invalid input.
    Header,
    /// Its header is admitted and the descriptions are returned, but the
    /// decode refuses its data as invalid input, leaving caller storage
    /// unchanged.
    Data,
    /// Every partial request is refused as unsupported.
    Unsupported,
    /// It is a valid codestream that the general path decodes.
    Served,
}

/// The malformed RGN, COD, POC, QCC, CAP, SIZ and CRG markers, damaged late
/// packets, trailing tile parts, oversized SIZ and out-of-range windows that
/// the retired HT ROI window route refused. The general Part 1 path that now
/// serves these windows refuses each malformed header and each damaged
/// packet its request reads; the neighbours that remain valid codestreams,
/// and the wider window, it decodes.
#[test]
fn ht_roi_window_neighbours_keep_the_general_path_refusals() {
    use WindowNeighbour::{Data, Header, Served, Unsupported};
    let bytes = codestream::encode_htj2k_roi_window_test_fixture(259, 263, 4, true, 7, 4).unwrap();
    let parsed = codestream::parse(&bytes).unwrap();
    let at = |kind| {
        parsed
            .markers
            .iter()
            .find(|m| m.marker == kind)
            .unwrap()
            .offset
    };
    use codestream::Marker::{Cap, Cod, Crg, Poc, Qcc, Rgn, Siz, Sot};
    let mut cases = Vec::new();
    for (offset, value, expected) in [
        (at(Rgn) + 4, 1, Header),
        (at(Rgn) + 5, 1, Header),
        (at(Rgn) + 6, 0, Data),
        (at(Rgn) + 6, 16, Served),
        (at(Rgn) + 6, 38, Header),
        (at(Cod) + 5, 4, Served),
        (at(Cod) + 9, 2, Header),
        (at(Cod) + 13, 0, Header),
        (at(Cod) + 14, 0x66, Served),
        (at(Poc) + 10, 1, Data),
        (at(Poc) + 8, 1, Data),
        (at(Qcc) + 6, 31 << 3, Unsupported),
        (at(Cap) + 8, 0x08, Header),
        (at(Cap) + 9, 11, Served),
        (at(Siz) + 41, 2, Data),
        (at(Crg) + 3, 5, Header),
    ] {
        let mut changed = bytes.clone();
        changed[offset] = value;
        cases.push((changed, expected));
    }
    // A damaged late packet of a tile the window does not read.
    let last = parsed
        .tiles
        .iter()
        .rfind(|part| part.tile_part_index == 0)
        .unwrap();
    let mut late = bytes.clone();
    late[last.payload_offset.unwrap() + last.payload_len.unwrap() - 1] = 0xff;
    cases.push((late, Served));
    // A non-empty trailing payload spliced into a tile part.
    let start = parsed.tiles[1].payload_offset.unwrap();
    let sot = parsed
        .markers
        .iter()
        .filter(|m| m.marker == Sot)
        .nth(1)
        .unwrap()
        .offset;
    let mut trailing = bytes.clone();
    trailing.splice(start..start, [0]);
    trailing[sot + 6..sot + 10].copy_from_slice(&15_u32.to_be_bytes());
    cases.push((trailing, Header));
    let mut oversized = bytes.clone();
    oversized[at(Siz) + 6..at(Siz) + 10].copy_from_slice(&u32::MAX.to_be_bytes());
    cases.push((oversized, Header));

    let window = |x, width| PartialDecodeOptions {
        region: Some(Region {
            x,
            y: 0,
            width,
            height: if width == 0 { 1 } else { 128 },
        }),
        components: ComponentSelection::Indices(vec![0]),
        target_layout: ComponentLayout::Planar,
        ..PartialDecodeOptions::default()
    };
    let request = window(0, 128);
    let info = decode_partial_info(&bytes, &request).unwrap();
    let (_, route) = decode_partial_routed(&bytes, &request).unwrap();
    assert_eq!(route, DecodeRoute::GeneralPart1);
    fn invalid<T>(result: &Result<T>) -> bool {
        matches!(result, Err(J2kError::InvalidInput { .. }))
    }
    fn unsupported<T>(result: &Result<T>) -> bool {
        matches!(result, Err(J2kError::Unsupported { .. }))
    }
    for (index, (input, expected)) in cases.iter().enumerate() {
        let message = format!("neighbour {index}: {expected:?}");
        let inspected = inspect(input, &InspectOptions::default()).map(|_| ());
        let described = decode_partial_info(input, &request);
        let components = decode_partial_component_info(input, &request).map(|_| ());
        let decoded = decode_partial(input, &request);
        match expected {
            Header => {
                assert!(invalid(&inspected), "{message}");
                assert!(invalid(&described), "{message}");
                assert!(invalid(&components), "{message}");
                assert!(invalid(&decoded), "{message}");
            }
            Data => {
                assert!(inspected.is_ok(), "{message}");
                assert_eq!(described.as_ref().unwrap(), &info, "{message}");
                assert!(components.is_ok(), "{message}");
                assert!(invalid(&decoded), "{message}");
            }
            Unsupported => {
                assert!(unsupported(&described), "{message}");
                assert!(unsupported(&components), "{message}");
                assert!(unsupported(&decoded), "{message}");
            }
            Served => {
                assert_eq!(decoded.unwrap().info, described.unwrap(), "{message}");
                continue;
            }
        }
        let mut caller = vec![0xa6; 128 * 128 * 2];
        {
            let mut planes =
                [PlaneMut::new(&mut caller, 128, 128, 256, info.sample_format).unwrap()];
            let mut target = ImageViewMut::Planar {
                info: &info,
                planes: &mut planes,
            };
            assert!(
                decode_partial_into(input, &mut target, &request).is_err(),
                "{message}"
            );
        }
        assert!(caller.iter().all(|&byte| byte == 0xa6), "{message}");
    }
    // An empty window is a parameter error; a window wider than the first
    // tile is decoded; a window whose origin overflows the image is refused.
    assert!(matches!(
        decode_partial(&bytes, &window(0, 0)),
        Err(J2kError::InvalidParameter { .. })
    ));
    let wider = window(0, 129);
    assert_eq!(
        decode_partial(&bytes, &wider).unwrap().info,
        decode_partial_info(&bytes, &wider).unwrap()
    );
    let overflowing = PartialDecodeOptions {
        region: Some(Region {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 1,
        }),
        ..request.clone()
    };
    assert!(invalid(&decode_partial(&bytes, &overflowing)));
    assert!(invalid(&decode_partial_info(&bytes, &overflowing)));
}
