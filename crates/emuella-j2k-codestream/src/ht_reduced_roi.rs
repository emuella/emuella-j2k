//! Admission envelope of the retired heterogeneous reduced ROI route, kept
//! so that Part 15 packet signalling validation walks the packets of its
//! sampled-RPCL shape, and the project-authored fixtures of that shape.
//! Project-authored from Part 1:2024 A.6.3, B.12.1.3 and H.1 (pages 51–52,
//! 97, 156), retrieval 34e5d1639b9f121807e620c001893ca9d2c8f977; Part
//! 15:2019 A.5 (page 38), retrieval 10baf9472429d52f5d6b5f9b7a892dbed395b1db.

use super::*;

fn outside(detail: &'static str) -> CodestreamError {
    unsupported(None, None, UnsupportedConstruct::HtBlockDecode, detail)
}

pub(super) fn envelope(c: &Codestream) -> bool {
    c.kind == CodestreamKind::Htj2k
        && c.siz.components.len() == 4
        && c.siz.components.iter().enumerate().all(|(i, component)| {
            (8..=16).contains(&component.bits_per_sample)
                && component.horizontal_separation == 1 + (i as u8 & 1)
                && component.vertical_separation == 1 + (i as u8 >> 1)
        })
        && c.siz.image_origin_x == 0
        && c.siz.image_origin_y == 0
        && c.siz.tile_origin_x == 0
        && c.siz.tile_origin_y == 0
        && c.siz.tile_count_x() == Ok(1)
        && c.siz.tile_count_y() == Ok(1)
        && matches!(c.tiles.as_slice(), [part] if part.tile_index == 0
            && part.tile_part_index == 0 && part.tile_part_count == Some(1))
        && u64::from(c.image_width()) * u64::from(c.image_height())
            <= MAX_NATIVE_PART1_PROFILE_COMPONENT_SAMPLES
        && (0..4).all(|i| {
            c.effective_coding_style(i).is_some_and(|s| {
                s.entropy_coder == EntropyCoder::HtBlockCoding
                    && s.code_block_style == 0x40
                    && s.decomposition_levels == 6
                    && s.transform
                        == if i == 3 {
                            WaveletTransform::Reversible53
                        } else {
                            WaveletTransform::Irreversible97
                        }
                    && !s.multiple_component_transform
                    && s.progression_order == ProgressionOrder::Rpcl
                    && (1..=4).contains(&s.layers)
                    && s.code_block_width_exponent == 6
                    && s.code_block_height_exponent == 6
                    && !s.sop_markers
                    && !s.eph_markers
                    && s.precincts_declared
                    && s.precinct_exponents[..7]
                        .iter()
                        .all(|&p| matches!(p, 0x77 | 0x88))
            })
        })
        && markers(c.markers.iter())
}

fn markers<'a>(segments: impl Iterator<Item = &'a MarkerSegment>) -> bool {
    let mut tile = false;
    let mut qcd = 0;
    let mut main_rgn = 0;
    let mut tile_rgn = 0;
    for segment in segments {
        match segment.marker {
            Marker::Sot => tile = true,
            Marker::Cod | Marker::Coc | Marker::Qcc if !tile => {}
            Marker::Qcd if !tile => qcd += 1,
            Marker::Rgn if tile => tile_rgn += 1,
            Marker::Rgn => main_rgn += 1,
            Marker::Soc
            | Marker::Siz
            | Marker::Cap
            | Marker::Cpf
            | Marker::Com
            | Marker::Sod
            | Marker::Eoc => {}
            _ => return false,
        }
    }
    tile && qcd == 1 && main_rgn == 1 && tile_rgn == 1
}

pub(super) fn resolve_maxshift(input: &[u8], c: &Codestream) -> Result<BoundedTileMaxshift> {
    if !envelope(c) {
        return Err(outside(
            "HT reduced ROI requires its bounded sampled-RPCL resource envelope",
        ));
    }
    let mut effective = None;
    for marker in c.markers.iter().filter(|m| m.marker == Marker::Rgn) {
        let rgn = parse_rgn_declaration(input, marker, &c.siz)?;
        if rgn.component_index != 0 || rgn.style != 0 || rgn.shift > 37 {
            return Err(outside(
                "HT reduced ROI requires legal component-zero main and tile Maxshift",
            ));
        }
        // The checked one-part envelope orders the sole tile assignment after
        // the sole main assignment. The latter remains validated, not applied.
        effective = Some(BoundedTileMaxshift {
            tile_index: 0,
            component_index: 0,
            shift: rgn.shift,
        });
    }
    effective.ok_or(CodestreamError::SizeOverflow)
}

/// Project-authored coefficient-domain fixture, not an application encoder.
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
pub fn encode_htj2k_reduced_roi_test_fixture(width: u32, height: u32) -> Result<Vec<u8>> {
    fixture(width, height, 12, false, 9, 4, 0x88)
}

/// Project-authored later empty HT-set announcement for signalling tests.
#[cfg(all(feature = "std", any(test, feature = "test-fixtures")))]
#[doc(hidden)]
pub fn encode_htj2k_reduced_roi_multiple_set_test_fixture() -> Result<Vec<u8>> {
    let input = encode_htj2k_reduced_roi_test_fixture(65, 97)?;
    let c = parse(&input)?;
    let (tile, payload) = single_part1_profile_tile(&input, &c)?;
    let contributions = parse_default_precinct_packets_from_source_with_ht_retention(
        &input,
        &c,
        tile,
        &ContiguousPacketSource { bytes: payload },
        None,
        None,
        None,
        PacketOrganisationConfig::HT_REDUCED_ROI,
        None,
        HtCodingSetRetention::NativeAdmission,
    )?
    .contributions;
    // The first code-block of the first packet, component zero's lowest
    // resolution.
    let first = contributions.first().ok_or(CodestreamError::SizeOverflow)?;
    let after = c.tiles[0]
        .payload_offset
        .ok_or(CodestreamError::SizeOverflow)?
        + first.payload_offset
        + first.codeword_len;
    let mut writer = PacketBitWriter::new();
    writer.write_bit(1)?;
    writer.write_bit(1)?;
    write_coding_pass_count(&mut writer, 3)?;
    writer.write_bit(0)?;
    let lblock = (usize::BITS - first.codeword_len.leading_zeros()).max(3) as u8;
    writer.write_bits(0, lblock + 1)?;
    writer.align();
    let sot = find_marker(&input, 0, Marker::Sot).ok_or(CodestreamError::SizeOverflow)?;
    let length = read_u32(&input, sot + 6)? + writer.bytes().len() as u32 - 1;
    let mut multiple = input.clone();
    multiple.splice(after..after + 1, writer.bytes().iter().copied());
    multiple[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
    Ok(multiple)
}

/// Project-authored heterogeneous sampled-RPCL Maxshift ROI codestream with
/// `layers` quality layers.
#[cfg(any(test, feature = "test-fixtures"))]
fn fixture(
    width: u32,
    height: u32,
    bits: u8,
    signed: bool,
    shift: u8,
    layers: u16,
    high: u8,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    write_native_main_header(
        &mut output,
        width,
        height,
        width,
        height,
        bits,
        4,
        false,
        6,
        &[8; 19],
        true,
        0,
        1,
    )?;
    let siz = find_marker(&output, 0, Marker::Siz).ok_or(CodestreamError::SizeOverflow)?;
    for i in 0..4 {
        output[siz + 40 + i * 3] = (bits - 1) | if signed { 0x80 } else { 0 };
        output[siz + 41 + i * 3] = 1 + (i as u8 & 1);
        output[siz + 42 + i * 3] = 1 + (i as u8 >> 1);
    }
    let cap = find_marker(&output, 0, Marker::Cap).ok_or(CodestreamError::SizeOverflow)?;
    output[cap + 8..cap + 10].copy_from_slice(&0x182a_u16.to_be_bytes());
    let cod = find_marker(&output, 0, Marker::Cod).ok_or(CodestreamError::SizeOverflow)?;
    output[cod + 4] = 1;
    output[cod + 5] = 2;
    output[cod + 6..cod + 8].copy_from_slice(&layers.to_be_bytes());
    output[cod + 13] = 0;
    output[cod + 2..cod + 4].copy_from_slice(&19_u16.to_be_bytes());
    let qcd = find_marker(&output, 0, Marker::Qcd).ok_or(CodestreamError::SizeOverflow)?;
    output.truncate(qcd);
    output.extend_from_slice(&[0x77, high, high, high, high, high, high]);
    output.extend_from_slice(&[0xff, 0x5c, 0, 41, 0x42]);
    for index in 0..19_u16 {
        output.extend_from_slice(&(((6 + index % 3) << 11) | (256 + 16 * index)).to_be_bytes());
    }
    output.extend_from_slice(&[
        0xff,
        0x5e,
        0,
        5,
        0,
        0,
        if shift == 15 { 14 } else { shift + 1 },
    ]);
    let mut segments = Vec::new();
    let mut bands = Vec::new();
    let mut schedule = BTreeMap::new();
    for i in 0..4_u8 {
        let sx = 1 + (i & 1);
        let sy = 1 + (i >> 1);
        let cw = width.div_ceil(u32::from(sx));
        let ch = height.div_ceil(u32::from(sy));
        let precincts = [0x77, high, high, high, high, high, high];
        let mut coc = alloc::vec![i, 1, 6, 4, 4, 0x40, u8::from(i == 3)];
        coc.extend_from_slice(&precincts);
        output.extend_from_slice(&[0xff, 0x53]);
        output.extend_from_slice(&(coc.len() as u16 + 2).to_be_bytes());
        output.extend_from_slice(&coc);
        if i != 0 {
            let mut qcc = alloc::vec![i, ((i + 2) << 5) | if i == 3 { 0 } else { 2 }];
            for index in 0..19_u16 {
                let exponent = 6 + index % 3;
                if i == 3 {
                    qcc.push((exponent as u8) << 3);
                } else {
                    qcc.extend_from_slice(&((exponent << 11) | (256 + 16 * index)).to_be_bytes());
                }
            }
            output.extend_from_slice(&[0xff, 0x5d]);
            output.extend_from_slice(&(qcc.len() as u16 + 2).to_be_bytes());
            output.extend_from_slice(&qcc);
        }
        let specs = decomp_subband_specs(cw, ch, 6)?;
        let mut plane = alloc::vec![0_i32;checked_component_sample_count(cw,ch)?];
        for spec in &specs {
            for y in 0..spec.height {
                for x in 0..spec.width {
                    let n = x + 3 * y + 5 * u32::from(spec.index) + u32::from(i);
                    let v = (n % 15) as i32 - 7;
                    plane[((spec.y + y) * cw + spec.x + x) as usize] = if i == 0 {
                        if n % 3 == 0 {
                            v * (1_i32 << shift)
                        } else {
                            v.signum()
                        }
                    } else {
                        v
                    };
                }
            }
        }
        let mut component_bands = Vec::new();
        for spec in specs {
            let available = 6 + spec.index % 3 + i + 1 + if i == 0 { shift } else { 0 };
            component_bands.push(encode_ht_decomp_subband_with_block_size(
                cw,
                &plane,
                spec,
                available,
                &mut segments,
                64,
            )?);
        }
        bands.push(component_bands);
        for r in 0..=6_u8 {
            let side = 1_u32 << (precincts[usize::from(r)] & 15);
            let (rw, rh) = resolution_dimensions(cw, ch, 6, r)?;
            for py in 0..rh.div_ceil(side) {
                for px in 0..rw.div_ceil(side) {
                    // Actual precinct origins in the reference grid, sorted
                    // by resolution then position then component: RPCL.
                    schedule.insert(
                        (
                            r,
                            py * side * (u32::from(sy) << (6 - r)),
                            px * side * (u32::from(sx) << (6 - r)),
                            i,
                        ),
                        (px, py, side),
                    );
                }
            }
        }
    }
    let mut packets = Vec::new();
    for ((r, _, _, i), (px, py, side)) in schedule {
        let axis = (if r == 0 { side } else { side / 2 }) / 64;
        let mut precinct = Vec::new();
        for band in bands[usize::from(i)].iter().filter(|b| b.resolution == r) {
            let mut part = band.clone();
            part.code_blocks
                .retain(|b| u32::from(b.x) / axis == px && u32::from(b.y) / axis == py);
            if part.code_blocks.is_empty() {
                continue;
            }
            for b in &mut part.code_blocks {
                b.x -= (px * axis) as u16;
                b.y -= (py * axis) as u16;
            }
            part.code_block_cols = part.code_blocks.iter().map(|b| b.x).max().unwrap() + 1;
            part.code_block_rows = part.code_blocks.iter().map(|b| b.y).max().unwrap() + 1;
            precinct.push(part);
        }
        for layer in 0..layers {
            let active = layer == (u16::from(i) + u16::from(r)) % layers;
            let mut writer = PacketBitWriter::new();
            writer.write_bit(u32::from(active))?;
            if active {
                for p in &precinct {
                    write_component_packet_header(
                        &mut writer,
                        p.code_block_cols,
                        p.code_block_rows,
                        &p.code_blocks,
                    )?;
                }
            }
            writer.align();
            packets.extend_from_slice(writer.bytes());
            if active {
                for p in &precinct {
                    for b in p.code_blocks.iter().filter(|b| b.included) {
                        packets.extend_from_slice(checked_slice(
                            &segments,
                            b.segment_offset,
                            b.segment_len,
                        )?);
                    }
                }
            }
        }
    }
    let start = output.len();
    write_tile_part(&mut output, 0, &packets, true)?;
    let length = read_u32(&output, start + 6)?;
    output[start + 6..start + 10].copy_from_slice(&(length + 7).to_be_bytes());
    output.splice(start + 12..start + 12, [0xff, 0x5e, 0, 5, 0, 0, shift]);
    Ok(output)
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::fmt::Write as _;
    use sha2::{Digest, Sha256};

    /// The grids, layer counts and precinct sizes of the fixtures, and the
    /// precision, signedness and effective shift of their components.
    const SHAPES: [(u32, u32, u16, u8); 4] = [
        (65, 97, 4, 0x88),
        (65, 97, 1, 0x77),
        (529, 401, 4, 0x88),
        (2057, 65, 3, 0x88),
    ];
    const FORMATS: [(u8, bool, u8); 4] =
        [(8, false, 1), (12, false, 9), (12, true, 3), (16, true, 9)];

    /// The SHA-256 digest of the samples that the retired `ht-reduced-roi`
    /// branch returned for component zero of
    /// [`encode_htj2k_reduced_roi_test_fixture`]`(65, 97)` at reduction
    /// three, recorded from the branch before it was deleted.
    const RETIRED_BRANCH_SAMPLES: &str =
        "ea536c40dae1e976b11659a9256ef935de1c590614fa22e120b8b343e2e0b42a";

    fn hex_digest(bytes: &[u8]) -> String {
        let mut encoded = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            write!(encoded, "{byte:02x}").unwrap();
        }
        encoded
    }

    fn general(input: &[u8], request: GeneralPart1Request<'_>) -> Result<DecodedImage> {
        let c = parse(input)?;
        let admission = plan_general_part1_codestream(input, &c)?;
        decode_general_part1_request(input, &c, &admission, request)
    }

    fn component_zero_at_reduction_three() -> GeneralPart1Request<'static> {
        GeneralPart1Request {
            components: Some(&[0]),
            discard_levels: 3,
            ..GeneralPart1Request::default()
        }
    }

    /// Component zero of a fixture at reduction three, reconstructed from the
    /// fixture's coefficient pattern independently of the decoder. Every
    /// coefficient is decoded to its last bit-plane, so a nonzero quantisation
    /// index q is reconstructed as q + r with the reconstruction parameter r
    /// for its sign (ISO/IEC 15444-1:2024 E.1.1.2, equation E-6, PDF page
    /// 130). The fixture places ROI coefficients, scaled by the Maxshift, at
    /// every third position, and background coefficients of magnitude one
    /// elsewhere; `roi_reconstruction` is r for the ROI coefficients, and the
    /// background keeps r = ½. Three levels of 9/7 synthesis follow, then
    /// rounding, the DC level shift and clamping to the native precision.
    fn oracle(width: u32, height: u32, bits: u8, signed: bool, roi_reconstruction: f32) -> Vec<u8> {
        let (ow, oh) = (width.div_ceil(8), height.div_ceil(8));
        let mut plane = vec![0.0_f32; (ow * oh) as usize];
        for spec in decomp_subband_specs(ow, oh, 3).unwrap() {
            let gain = match spec.kind {
                PacketSubbandKind::LowLow => 1.0,
                PacketSubbandKind::HighHigh => 4.0,
                _ => 2.0,
            };
            let exponent = 6 + spec.index % 3;
            let delta = (2.0_f32).powi(i32::from(bits) - i32::from(exponent))
                * (1.0 + (256 + 16 * u32::from(spec.index)) as f32 / 2048.0)
                * gain;
            for y in 0..spec.height {
                for x in 0..spec.width {
                    let n = x + 3 * y + 5 * u32::from(spec.index);
                    let v = (n % 15) as i32 - 7;
                    let q = if n % 3 == 0 {
                        v as f32 + roi_reconstruction * v.signum() as f32
                    } else {
                        v.signum() as f32 * 1.5
                    };
                    plane[((spec.y + y) * ow + spec.x + x) as usize] = q * delta;
                }
            }
        }
        inverse_irreversible_9_7_levels_with_scratch(
            &mut plane,
            ow as usize,
            ow,
            oh,
            3,
            &mut vec![0.0; ow.max(oh) as usize * 2],
        )
        .unwrap();
        let level = if signed { 0 } else { 1_i32 << (bits - 1) };
        let low = if signed { -(1_i32 << (bits - 1)) } else { 0 };
        let high = (1_i32 << (bits - u8::from(signed))) - 1;
        let mut samples = Vec::new();
        for v in plane {
            let value = (v.round_ties_even() as i32 + level).clamp(low, high);
            if bits <= 8 {
                samples.push(value as u8);
            } else {
                samples.extend_from_slice(&(value as i16).to_le_bytes());
            }
        }
        samples
    }

    /// The general Part 1 path reconstructs every fixture's component zero at
    /// reduction three with r = ½ for the ROI coefficients, as the oracle
    /// does. The retired `ht-reduced-roi` branch returned the oracle's
    /// samples with r = 0, as its recorded digest shows, so the two paths
    /// differ only in the reconstruction parameter, which the decoder may
    /// choose (E.1.1.2). On the parity fixture that difference reaches 115 of
    /// the 117 samples, by at most 132.
    #[test]
    fn reduced_roi_outputs_differ_only_in_the_reconstruction_parameter() {
        for (width, height, layers, precinct) in SHAPES {
            for (bits, signed, shift) in FORMATS {
                let context = format!(
                    "{width}x{height} layers={layers} bits={bits} signed={signed} shift={shift}"
                );
                let input = fixture(width, height, bits, signed, shift, layers, precinct).unwrap();
                let decoded = general(&input, component_zero_at_reduction_three())
                    .unwrap_or_else(|error| panic!("{context}: {error:?}"));
                assert_eq!(
                    (
                        decoded.width,
                        decoded.height,
                        decoded.bits_per_sample,
                        decoded.signed
                    ),
                    (width.div_ceil(8), height.div_ceil(8), bits, signed),
                    "{context}"
                );
                assert_eq!(
                    decoded.components[0].samples,
                    oracle(width, height, bits, signed, 0.5),
                    "{context}"
                );
                assert_ne!(
                    oracle(width, height, bits, signed, 0.0),
                    oracle(width, height, bits, signed, 0.5),
                    "{context}"
                );
            }
        }
        let input = encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
        let general_samples = general(&input, component_zero_at_reduction_three())
            .unwrap()
            .components
            .remove(0)
            .samples;
        let retired = oracle(65, 97, 12, false, 0.0);
        assert_eq!(hex_digest(&retired), RETIRED_BRANCH_SAMPLES);
        let differences: Vec<i32> = general_samples
            .as_chunks::<2>()
            .0
            .iter()
            .zip(retired.as_chunks::<2>().0)
            .map(|(general, retired)| {
                (i32::from(i16::from_le_bytes(*general)) - i32::from(i16::from_le_bytes(*retired)))
                    .abs()
            })
            .filter(|&difference| difference != 0)
            .collect();
        assert_eq!(
            (differences.len(), differences.iter().max().copied()),
            (115, Some(132))
        );
    }

    /// The four-layer 65×97 parity fixture places resolution r of component
    /// c in layer (c + r) mod 4, but its packet headers code each code-block
    /// inclusion tag tree as in the first layer: to the first layer's
    /// threshold, with value zero for an included block. A tag tree carries
    /// the layer of first inclusion and is coded up to the current layer
    /// (ISO/IEC 15444-1:2024 B.10.4, PDF page 92), so in a later layer's
    /// packet a decoder reads the bits after a not-included block's leaf as
    /// more of its tag tree. Component two's first-resolution HL code-block,
    /// all zero and never included, is misread so: the decoder takes it as
    /// included, with a zero bit-plane count that puts its cleanup pass below
    /// the sub-band's least significant bit-plane (B.10.5 and E.1, equation
    /// E-2, PDF pages 92 and 129; ISO/IEC 15444-15:2019 7.6 and B.3, PDF
    /// pages 30–31 and 41). The codestream is not conformant, and the general
    /// path refuses every request that reconstructs that block. Components
    /// zero, one and three have no never-included block and decode; the
    /// one-layer fixture of the same shape decodes at full resolution.
    #[test]
    fn four_layer_reduced_roi_fixture_signals_an_impossible_cleanup_pass() {
        let below_lsb = |result: Result<DecodedImage>| {
            matches!(
                result,
                Err(CodestreamError::InvalidMarker { message, .. })
                    if message.contains("below the sub-band's least significant bit-plane")
            )
        };
        let input = encode_htj2k_reduced_roi_test_fixture(65, 97).unwrap();
        assert!(below_lsb(general(&input, GeneralPart1Request::default())));
        for discard_levels in 0..=6 {
            for component in [0_u16, 1, 2, 3] {
                let decoded = general(
                    &input,
                    GeneralPart1Request {
                        components: Some(&[component]),
                        discard_levels,
                        ..GeneralPart1Request::default()
                    },
                );
                if component == 2 && discard_levels < 6 {
                    assert!(below_lsb(decoded), "{component} {discard_levels}");
                } else {
                    assert!(decoded.is_ok(), "{component} {discard_levels}: {decoded:?}");
                }
            }
        }
        let one_layer = fixture(65, 97, 12, false, 9, 1, 0x88).unwrap();
        assert_eq!(
            general(&one_layer, GeneralPart1Request::default())
                .unwrap()
                .components
                .len(),
            4
        );
    }

    #[test]
    fn reduced_roi_quantiser_precedence_packet_counts_and_marker_scan() {
        let input = fixture(529, 145, 12, false, 9, 4, 0x88).unwrap();
        let c = parse(&input).unwrap();
        assert!(envelope(&c));
        assert_eq!(resolve_maxshift(&input, &c).unwrap().shift, 9);
        let (tile, payload) = single_part1_profile_tile(&input, &c).unwrap();
        let packets = parse_default_precinct_packets_from_source_with_ht_retention(
            &input,
            &c,
            tile,
            &ContiguousPacketSource { bytes: payload },
            None,
            None,
            None,
            PacketOrganisationConfig::HT_REDUCED_ROI,
            None,
            HtCodingSetRetention::NativeAdmission,
        )
        .unwrap();
        assert_eq!(packets.packet_count, 144);
        assert!((0..4).all(|i| packets.contributions.iter().any(|b| b.component_index == i)));
        // The tile RGN overrides the main one, and an unselected component's
        // quantiser does not reach component zero; component zero's does.
        let baseline = general(&input, component_zero_at_reduction_three()).unwrap();
        let rgn = c.markers.iter().find(|m| m.marker == Marker::Rgn).unwrap();
        let qcc = c.markers.iter().find(|m| m.marker == Marker::Qcc).unwrap();
        for offset in [rgn.offset + 6, qcc.offset + 7] {
            let mut changed = input.clone();
            changed[offset] ^= 1;
            assert_eq!(
                general(&changed, component_zero_at_reduction_three()).unwrap(),
                baseline
            );
        }
        let qcd = c.markers.iter().find(|m| m.marker == Marker::Qcd).unwrap();
        let mut changed = input.clone();
        changed[qcd.offset + 6] ^= 127;
        assert_ne!(
            general(&changed, component_zero_at_reduction_three()).unwrap(),
            baseline
        );
        for copies in [1, 64, 1024] {
            let mut extended = c.markers.clone();
            let com = MarkerSegment {
                marker: Marker::Com,
                offset: 0,
                data_offset: 0,
                data_len: 0,
            };
            extended.splice(1..1, core::iter::repeat_n(com, copies));
            let visits = core::cell::Cell::new(0);
            assert!(markers(
                extended.iter().inspect(|_| visits.set(visits.get() + 1))
            ));
            assert_eq!(visits.get(), extended.len());
        }
    }

    /// Packet signalling validation walks the packets of this shape, so a
    /// later HT set that SINGLEHT forbids is invalid whatever the unused main
    /// shift, and permitted once CAP allows multiple sets.
    #[test]
    fn reduced_roi_singleht_contradiction_is_invalid() {
        let multiple = encode_htj2k_reduced_roi_multiple_set_test_fixture().unwrap();
        let cap = find_marker(&multiple, 0, Marker::Cap).unwrap();
        let main = find_marker(&multiple, 0, Marker::Rgn).unwrap();
        for bound in [0x2a, 0x2b] {
            for main_shift in [None, Some(0), Some(16), Some(37)] {
                let mut input = multiple.clone();
                input[cap + 9] = bound;
                if let Some(main_shift) = main_shift {
                    input[main + 6] = main_shift;
                }
                assert!(
                    matches!(
                        validate_part15_packet_signalling(&input, &parse(&input).unwrap()),
                        Err(CodestreamError::InvalidMarker {
                            marker: Some(Marker::Cap),
                            ..
                        })
                    ),
                    "{bound:#x} {main_shift:?}"
                );
            }
        }
        let mut permitted = multiple;
        permitted[cap + 8] |= 0x20;
        assert!(validate_part15_packet_signalling(&permitted, &parse(&permitted).unwrap()).is_ok());
    }
}
