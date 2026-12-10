//! The bounded HT ROI packet envelope and its Maxshift resolution, under
//! which packet validation reports SINGLEHT contradictions as invalid
//! signalling. Windows of these codestreams decode on the general Part 1
//! path.
//!
//! Project-authored from ISO/IEC 15444-1:2024 A.6.3, A.6.6, B.12.3 and H.1
//! (physical pages 51–52, 54–55, 99 and 156), retrieval
//! 34e5d1639b9f121807e620c001893ca9d2c8f977, and Part 15:2019 A.5 (page 38),
//! retrieval 10baf9472429d52f5d6b5f9b7a892dbed395b1db. No external payloads or
//! implementation material are used. This module does not grant Part 1 routes.

use super::*;

pub(super) fn envelope(c: &Codestream) -> bool {
    c.kind == CodestreamKind::Htj2k
        && c.markers.iter().any(|m| m.marker == Marker::Rgn)
        && c.siz.components.len() == 1
        && c.siz.components.iter().all(|component| {
            (1..=16).contains(&component.bits_per_sample)
                && component.horizontal_separation == 1
                && component.vertical_separation == 1
        })
        && c.siz.image_origin_x == 0
        && c.siz.image_origin_y == 0
        && c.siz.tile_origin_x == 0
        && c.siz.tile_origin_y == 0
        && matches!(c.siz.tile_width, 32 | 64 | 128)
        && matches!(c.siz.tile_height, 32 | 64 | 128)
        && c.siz
            .tile_count_x()
            .ok()
            .zip(c.siz.tile_count_y().ok())
            .and_then(|(x, y)| x.checked_mul(y))
            .is_some_and(|n| n <= 64)
        && c.coding_style.is_some_and(|style| {
            style.entropy_coder == EntropyCoder::HtBlockCoding
                && style.code_block_style == 0x40
                && style.decomposition_levels == 1
                && style.transform == WaveletTransform::Reversible53
                && !style.multiple_component_transform
                && (1..=8).contains(&style.layers)
                && style.progression_order == ProgressionOrder::Pcrl
                && matches!(style.code_block_width_exponent, 5 | 6)
                && matches!(style.code_block_height_exponent, 5 | 6)
                && style.precincts_declared
                && style.precinct_exponents[..2] == [0x77, 0x88]
        })
        && c.markers.iter().all(|m| {
            matches!(
                m.marker,
                Marker::Soc
                    | Marker::Siz
                    | Marker::Cap
                    | Marker::Cpf
                    | Marker::Cod
                    | Marker::Qcd
                    | Marker::Qcc
                    | Marker::Poc
                    | Marker::Crg
                    | Marker::Com
                    | Marker::Tlm
                    | Marker::Rgn
                    | Marker::Sot
                    | Marker::Sod
                    | Marker::Eoc
            )
        })
}

fn outside(marker: Marker, detail: &'static str) -> CodestreamError {
    unsupported(
        None,
        Some(marker),
        UnsupportedConstruct::HtBlockDecode,
        detail,
    )
}

/// Recheck the independently granted HT packet envelope, including every
/// header scope. Empty trailing parts do not create additional packet sources.
pub(super) fn resolve_maxshift(input: &[u8], c: &Codestream) -> Result<BoundedTileMaxshift> {
    if !envelope(c) {
        return Err(outside(
            Marker::Cod,
            "HT ROI window requires its bounded native coding envelope",
        ));
    }
    let mut active_part = None;
    let mut assignment = None;
    for marker in &c.markers {
        match marker.marker {
            Marker::Sot => {
                active_part = Some(parse_sot(
                    checked_slice(input, marker.data_offset, marker.data_len)?,
                    marker.offset,
                )?)
            }
            Marker::Rgn => {
                let part = active_part.ok_or_else(|| {
                    outside(Marker::Rgn, "HT ROI requires a tile-zero header assignment")
                })?;
                let rgn = parse_rgn_declaration(input, marker, &c.siz)?;
                if part.tile_index != 0
                    || part.tile_part_index != 0
                    || rgn.component_index != 0
                    || rgn.style != 0
                    || !(1..=15).contains(&rgn.shift)
                    || assignment.is_some()
                {
                    return Err(outside(
                        Marker::Rgn,
                        "HT ROI requires one tile-zero/component-zero Maxshift of one through fifteen",
                    ));
                }
                assignment = Some(BoundedTileMaxshift {
                    tile_index: 0,
                    component_index: 0,
                    shift: rgn.shift,
                });
            }
            Marker::Cod | Marker::Qcd | Marker::Qcc | Marker::Poc | Marker::Crg | Marker::Tlm
                if active_part.is_some() =>
            {
                return Err(outside(
                    marker.marker,
                    "HT ROI does not admit other functional tile-header overrides",
                ));
            }
            _ => {}
        }
    }
    let assignment = assignment.ok_or_else(|| {
        outside(
            Marker::Rgn,
            "HT ROI window requires an actual Maxshift assignment",
        )
    })?;
    for tile in tile_rects(c)? {
        let parts = c
            .tiles
            .iter()
            .filter(|part| part.tile_index == tile.tile_index)
            .collect::<Vec<_>>();
        if !(1..=4).contains(&parts.len())
            || parts.iter().enumerate().any(|(i, part)| {
                usize::from(part.tile_part_index) != i
                    || part.tile_part_count.map(usize::from) != Some(parts.len())
                    || (i != 0 && part.payload_len != Some(0))
            })
        {
            return Err(outside(
                Marker::Sot,
                "HT ROI admits one payload part and at most three empty trailing parts per tile",
            ));
        }
    }
    if parse_bounded_main_header_poc(input, c)?.is_none() {
        return Err(outside(
            Marker::Poc,
            "HT ROI requires a full-domain main-header LRCP progression volume",
        ));
    }
    validate_bounded_informational_crg(input, c)?;
    Ok(assignment)
}

/// Generate coefficient-domain ROI evidence without external source samples.
/// This is synthetic test support, not an application encoder profile.
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
pub fn encode_htj2k_roi_window_test_fixture(
    width: u32,
    height: u32,
    bits: u8,
    signed: bool,
    shift: u8,
    parts: u8,
) -> Result<Vec<u8>> {
    fixture(width, height, bits, signed, shift, parts, 8, 64, true, true).map(|(bytes, _)| bytes)
}

#[allow(clippy::too_many_arguments)]
#[cfg(any(test, feature = "test-fixtures"))]
fn fixture(
    width: u32,
    height: u32,
    bits: u8,
    signed: bool,
    shift: u8,
    parts: u8,
    layers: u16,
    block_size: u32,
    sop: bool,
    eph: bool,
) -> Result<(Vec<u8>, Vec<i32>)> {
    if width == 0
        || height == 0
        || width > 1024
        || height > 1024
        || !(1..=16).contains(&bits)
        || !(1..=15).contains(&shift)
        || !(1..=4).contains(&parts)
        || !(1..=8).contains(&layers)
        || !matches!(block_size, 32 | 64)
    {
        return Err(CodestreamError::SizeOverflow);
    }
    let mut output = Vec::new();
    // Coefficient values need four magnitude bits independent of native sample
    // precision. Guard two exercises the non-default HT transfer alignment.
    write_native_main_header(
        &mut output,
        width,
        height,
        128,
        128,
        bits,
        1,
        false,
        1,
        &[5, 5, 5, 5],
        true,
        0,
        layers,
    )?;
    output[42] |= if signed { 0x80 } else { 0 };
    let cap = find_marker(&output, 0, Marker::Cap).ok_or(CodestreamError::SizeOverflow)?;
    output[cap + 8..cap + 10].copy_from_slice(&0x180a_u16.to_be_bytes());
    let cod = find_marker(&output, 0, Marker::Cod).ok_or(CodestreamError::SizeOverflow)?;
    output[cod + 2..cod + 4].copy_from_slice(&14_u16.to_be_bytes());
    output[cod + 4] = 1 | (u8::from(sop) << 1) | (u8::from(eph) << 2);
    output[cod + 5] = 3;
    output[cod + 10] = if block_size == 32 { 3 } else { 4 };
    output[cod + 11] = output[cod + 10];
    output.splice(cod + 14..cod + 14, [0x77, 0x88]);
    let qcd = find_marker(&output, 0, Marker::Qcd).ok_or(CodestreamError::SizeOverflow)?;
    output[qcd + 4] = 0x40;
    // Effective QCC differs from the unused QCD default.
    output.extend_from_slice(&[0xff, 0x5d, 0, 8, 0, 0x40, 0x20, 0x20, 0x20, 0x20]);
    output.extend_from_slice(&[0xff, 0x5f, 0, 9, 0, 0]);
    output.extend_from_slice(&layers.to_be_bytes());
    output.extend_from_slice(&[33, 255, 0]);
    output.extend_from_slice(&[0xff, 0x63, 0, 6, 0, 11, 0, 17]);
    let mut expected = Vec::new();
    for ty in 0..height.div_ceil(128) {
        for tx in 0..width.div_ceil(128) {
            let tile = (ty * width.div_ceil(128) + tx) as u16;
            let w = (width - tx * 128).min(128);
            let h = (height - ty * 128).min(128);
            let original = (0..w * h)
                .map(|i| {
                    let value = (i.wrapping_mul(17).wrapping_add(i / 7) % 9) as i32 - 4;
                    if i % 3 == 0 { value } else { value.signum() }
                })
                .collect::<Vec<_>>();
            let encoded = original
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    if tile == 0 && i % 3 == 0 {
                        *v * (1_i32 << shift)
                    } else {
                        *v
                    }
                })
                .collect::<Vec<_>>();
            if tile == 0 {
                expected = original;
            }
            let mut segments = Vec::new();
            let subbands = decomp_subband_specs(w, h, 1)?
                .into_iter()
                .map(|spec| {
                    encode_ht_decomp_subband_with_block_size(
                        w,
                        &encoded,
                        spec,
                        5 + if tile == 0 { shift } else { 0 },
                        &mut segments,
                        block_size,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let mut packet = Vec::new();
            for layer in 0..layers {
                for resolution in 0..=1_u8 {
                    if sop {
                        packet.extend_from_slice(&[0xff, 0x91, 0, 4]);
                        packet
                            .extend_from_slice(&(2 * layer + u16::from(resolution)).to_be_bytes());
                    }
                    let contributes = layer == u16::from(resolution) % layers;
                    let active = subbands
                        .iter()
                        .filter(|s| s.resolution == resolution && !s.code_blocks.is_empty())
                        .collect::<Vec<_>>();
                    let mut writer = PacketBitWriter::new();
                    writer.write_bit(u32::from(contributes))?;
                    if contributes {
                        for subband in &active {
                            write_component_packet_header(
                                &mut writer,
                                subband.code_block_cols,
                                subband.code_block_rows,
                                &subband.code_blocks,
                            )?;
                        }
                    }
                    writer.align();
                    packet.extend_from_slice(writer.bytes());
                    if eph {
                        packet.extend_from_slice(&[0xff, 0x92]);
                    }
                    if contributes {
                        for subband in &active {
                            for b in subband.code_blocks.iter().filter(|b| b.included) {
                                packet.extend_from_slice(
                                    &segments[b.segment_offset..b.segment_offset + b.segment_len],
                                );
                            }
                        }
                    }
                }
            }
            for part in 0..parts {
                let start = output.len();
                output.extend_from_slice(&[0xff, 0x90, 0, 10]);
                output.extend_from_slice(&tile.to_be_bytes());
                output.extend_from_slice(&[0; 4]);
                output.extend_from_slice(&[part, parts]);
                if tile == 0 && part == 0 {
                    output.extend_from_slice(&[0xff, 0x5e, 0, 5, 0, 0, shift]);
                }
                output.extend_from_slice(&[0xff, 0x93]);
                if part == 0 {
                    output.extend_from_slice(&packet);
                }
                let len = (output.len() - start) as u32;
                output[start + 6..start + 10].copy_from_slice(&len.to_be_bytes());
            }
        }
    }
    output.extend_from_slice(&[0xff, 0xd9]);
    if parts > 1 {
        let parsed = parse(&output)?;
        let first = parsed
            .markers
            .iter()
            .find(|m| m.marker == Marker::Sot)
            .ok_or(CodestreamError::SizeOverflow)?
            .offset;
        let mut tlm = alloc::vec![0xff, 0x55];
        tlm.extend_from_slice(&(4_u16 + 5 * parsed.tiles.len() as u16).to_be_bytes());
        tlm.extend_from_slice(&[0, 0x50]);
        for part in &parsed.tiles {
            tlm.push(part.tile_index as u8);
            tlm.extend_from_slice(
                &part
                    .tile_part_length
                    .ok_or(CodestreamError::SizeOverflow)?
                    .to_be_bytes(),
            );
        }
        output.splice(first..first, tlm);
    }
    Ok((output, expected))
}

#[cfg(all(test, feature = "std"))]
pub(crate) mod tests {
    use super::*;

    /// The general Part 1 decode of the component-zero window `r` at full
    /// resolution, in the codestream domain.
    pub(crate) fn general_window(input: &[u8], r: TileRegionRequest) -> Result<DecodedImage> {
        let c = parse(input)?;
        let admission = plan_general_part1_codestream(input, &c)?;
        decode_general_part1_request(
            input,
            &c,
            &admission,
            GeneralPart1Request {
                components: Some(&[0]),
                before_component_transform: true,
                region: Some(ReferenceGridRect::from_origin_and_size(
                    r.x, r.y, r.width, r.height,
                )?),
                ..GeneralPart1Request::default()
            },
        )
    }

    fn region(w: u32, h: u32) -> TileRegionRequest {
        TileRegionRequest {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }

    /// The general path restores the authored ROI coefficients of tile zero
    /// for each Maxshift, precision and signedness, in whole-tile and
    /// cropped windows.
    #[test]
    fn ht_roi_restores_signed_thresholds_and_native_windows() {
        for shift in [1, 3, 7, 15] {
            for bits in [1, 4, 8, 12, 16] {
                for signed in [false, true] {
                    for (w, h, parts, layers, block, sop, eph) in [
                        (17, 29, 1, 1, 32, false, false),
                        (129, 135, 4, 8, 64, true, true),
                    ] {
                        let (bytes, mut expected) =
                            fixture(w, h, bits, signed, shift, parts, layers, block, sop, eph)
                                .unwrap_or_else(|error| panic!("fixture {w}x{h} bits={bits} signed={signed} shift={shift}: {error:?}"));
                        assert_eq!(
                            resolve_maxshift(&bytes, &parse(&bytes).unwrap())
                                .unwrap()
                                .shift,
                            shift
                        );
                        let tw = w.min(128);
                        let th = h.min(128);
                        inverse_reversible_5_3_levels_with_scratch(
                            &mut expected,
                            tw as usize,
                            tw,
                            th,
                            1,
                            &mut vec![0; tw.max(th) as usize * 3],
                        )
                        .unwrap();
                        let expected =
                            component_sample_slice_to_bytes(bits, signed, &expected).unwrap();
                        let decoded = general_window(&bytes, region(tw, th)).unwrap();
                        assert_eq!(
                            decoded.components[0].samples, expected,
                            "shift={shift} bits={bits} signed={signed}"
                        );
                        assert_eq!((decoded.bits_per_sample, decoded.signed), (bits, signed));
                        let decoded = general_window(
                            &bytes,
                            TileRegionRequest {
                                x: 3,
                                y: 5,
                                width: 7,
                                height: 9,
                            },
                        )
                        .unwrap();
                        let b = usize::from(bits.div_ceil(8));
                        let oracle = (5..14)
                            .flat_map(|y| {
                                expected[(y * tw as usize + 3) * b..(y * tw as usize + 10) * b]
                                    .iter()
                                    .copied()
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(decoded.components[0].samples, oracle);
                    }
                }
            }
        }
    }

    #[test]
    fn ht_roi_transfer_threshold_is_in_the_extended_magnitude_domain() {
        for shift in [1, 3, 7, 15] {
            let threshold = 1_i32 << shift;
            let input = [
                -threshold - 1,
                -threshold,
                -threshold + 1,
                -1,
                0,
                1,
                threshold - 1,
                threshold,
                threshold + 1,
            ];
            let mut restored = input;
            realign_bounded_maxshift_coefficients(&mut restored, shift).unwrap();
            assert_eq!(
                restored,
                [-1, -1, -threshold + 1, -1, 0, 1, threshold - 1, 1, 1]
            );
        }
    }

    /// The general path's tile-zero window is unchanged by the guard bits
    /// and by the native tile axes.
    #[test]
    fn ht_roi_resolves_guard_alignment_and_small_native_tile_axes() {
        let (bytes, _) = fixture(17, 29, 12, true, 7, 1, 3, 32, true, false).unwrap();
        let original = general_window(&bytes, region(17, 29)).unwrap();
        let qcc = find_marker(&bytes, 0, Marker::Qcc).unwrap();
        let siz = find_marker(&bytes, 0, Marker::Siz).unwrap();
        for guard in [1, 2, 3] {
            for (width, height) in [(32_u32, 64_u32), (64, 32), (128, 128)] {
                let mut changed = bytes.clone();
                changed[qcc + 5] = guard << 5;
                changed[qcc + 6..qcc + 10].fill((6 - guard) << 3);
                changed[siz + 22..siz + 26].copy_from_slice(&width.to_be_bytes());
                changed[siz + 26..siz + 30].copy_from_slice(&height.to_be_bytes());
                assert_eq!(general_window(&changed, region(17, 29)).unwrap(), original);
            }
        }
    }

    #[test]
    fn ht_roi_singleht_contradictions_remain_invalid() {
        let mut bytes = encode_htj2k_one_decomp_two_layer_multiple_set_test_fixture().unwrap();
        let siz = find_marker(&bytes, 0, Marker::Siz).unwrap();
        bytes[siz + 22..siz + 26].copy_from_slice(&128_u32.to_be_bytes());
        bytes[siz + 26..siz + 30].copy_from_slice(&128_u32.to_be_bytes());
        let cod = find_marker(&bytes, 0, Marker::Cod).unwrap();
        bytes[cod + 2..cod + 4].copy_from_slice(&14_u16.to_be_bytes());
        bytes[cod + 4] = 1;
        bytes[cod + 5] = 3;
        bytes.splice(cod + 14..cod + 14, [0x77, 0x88]);
        let sot = find_marker(&bytes, 0, Marker::Sot).unwrap();
        bytes.splice(sot..sot, [0xff, 0x5f, 0, 9, 0, 0, 0, 2, 33, 255, 0]);
        // Without RGN this belongs to the existing default structural route.
        // The ROI selector must not intercept it and hide the contradiction.
        let parsed = parse(&bytes).unwrap();
        assert!(!envelope(&parsed));
        assert!(matches!(
            validate_part15_packet_signalling(&bytes, &parsed),
            Err(CodestreamError::InvalidMarker {
                marker: Some(Marker::Cap),
                ..
            })
        ));
        let sot = find_marker(&bytes, 0, Marker::Sot).unwrap();
        let len = read_u32(&bytes, sot + 6).unwrap();
        bytes[sot + 6..sot + 10].copy_from_slice(&(len + 7).to_be_bytes());
        bytes.splice(sot + 12..sot + 12, [0xff, 0x5e, 0, 5, 0, 0, 7]);
        let cap = find_marker(&bytes, 0, Marker::Cap).unwrap();
        bytes[cap + 8] = 0x18;
        let parsed = parse(&bytes).unwrap();
        assert!(envelope(&parsed));
        assert!(matches!(
            validate_part15_packet_signalling(&bytes, &parsed),
            Err(CodestreamError::InvalidMarker {
                marker: Some(Marker::Cap),
                ..
            })
        ));
        bytes[cap + 8] = 0x38;
        assert!(validate_part15_packet_signalling(&bytes, &parse(&bytes).unwrap()).is_ok());
    }

    /// The largest admitted grid is still one visit per packet, with at most
    /// one retained HT set per code-block.
    #[test]
    fn ht_roi_packet_walk_visits_each_packet_of_the_largest_grid_once() {
        let (many, _) = fixture(1024, 1024, 4, true, 7, 4, 8, 64, true, true).unwrap();
        let c = parse(&many).unwrap();
        assert!(envelope(&c));
        let mut packets = 0;
        for rect in tile_rects(&c).unwrap() {
            let p = c
                .tiles
                .iter()
                .find(|p| p.tile_index == rect.tile_index)
                .unwrap();
            let payload = tile_payload(&many, p).unwrap();
            let parsed = parse_default_precinct_packets_from_source_with_ht_retention(
                &many,
                &c,
                rect,
                &ContiguousPacketSource { bytes: payload },
                None,
                None,
                None,
                PacketOrganisationConfig::HT_ROI_WINDOW,
                None,
                HtCodingSetRetention::NativeAdmission,
            )
            .unwrap();
            packets += parsed.packet_count;
            assert!(
                parsed
                    .contributions
                    .iter()
                    .all(|c| c.ht_coding_set_count() <= 1)
            );
        }
        assert_eq!(packets, 64 * 2 * 8);
    }
}
