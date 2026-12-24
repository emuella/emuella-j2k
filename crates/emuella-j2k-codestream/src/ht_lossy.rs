//! Implementation-facing bounded irreversible HT orchestration.
//! This module owns the selected two-level target-rate contract documented in
//! ht-lossy-calibration.md, shared with the additive high-level lossy API.
use super::*;

const IRREVERSIBLE_QCD_GUARD_BITS: u8 = 3;
pub const MAX_CODESTREAM_BYTES: usize = 32 * 1024 * 1024;
const MAX_PIXELS: usize = 1_048_576;

pub(super) fn resource_error() -> CodestreamError {
    unsupported(
        None,
        Some(Marker::Siz),
        UnsupportedConstruct::PacketDecode,
        "irreversible HT resource limit exceeded",
    )
}
pub(super) fn reserved<T>(len: usize) -> Result<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| CodestreamError::allocation_failed())?;
    Ok(values)
}
pub(super) fn zeroed<T: Clone>(len: usize, value: T) -> Result<Vec<T>> {
    let mut values = reserved(len)?;
    values.resize(len, value);
    Ok(values)
}
fn dimensions(width: u32, height: u32, components: usize) -> Result<usize> {
    if !(4..=8192).contains(&width) || !(4..=8192).contains(&height) || !matches!(components, 1 | 3)
    {
        return Err(resource_error());
    }
    let pixels = checked_component_sample_count(width, height)?;
    if pixels > MAX_PIXELS {
        return Err(resource_error());
    }
    Ok(pixels)
}

/// Validate the shared format, geometry, resources and rate before layout conversion.
/// Returns the floored raw byte budget without allocating image-sized storage.
pub fn encode_byte_budget(
    width: u32,
    height: u32,
    bits: u8,
    components: usize,
    bits_per_pixel: f32,
) -> Result<usize> {
    let pixels = dimensions(width, height, components)?;
    if !matches!(bits, 8 | 16) {
        return Err(unsupported(
            None,
            Some(Marker::Siz),
            UnsupportedConstruct::SamplePrecision,
            "irreversible HT requires matching unsigned U8 or U16_LE planes",
        ));
    }
    byte_budget(pixels, bits_per_pixel)
}

/// Encode the selected internal HT profile from unsigned planar byte views.
/// Strides are bytes, U16 samples are little-endian, and all planes have the
/// same 8- or 16-bit precision. No MCT or layout conversion is performed.
/// Rate is complete raw-codestream bits per reference pixel, excluding wrapping.
/// The exact f32 is widened to f64, whole bits and then whole bytes are floored.
/// Invalid or unattainable rates fail; successful output is never padded.
pub fn encode_planar(
    width: u32,
    height: u32,
    bits: u8,
    planes: &[&[u8]],
    strides: &[usize],
    bits_per_pixel: f32,
) -> Result<Vec<u8>> {
    let pixels = dimensions(width, height, planes.len())?;
    if !matches!(bits, 8 | 16) || strides.len() != planes.len() {
        return Err(unsupported(
            None,
            Some(Marker::Siz),
            UnsupportedConstruct::SamplePrecision,
            "irreversible HT requires matching unsigned U8 or U16_LE planes",
        ));
    }
    let budget = encode_byte_budget(width, height, bits, planes.len(), bits_per_pixel)?;
    let row_bytes = width as usize * usize::from(bits / 8);
    for (plane, &stride) in planes.iter().zip(strides) {
        let extent = stride
            .checked_mul(height as usize - 1)
            .and_then(|n| n.checked_add(row_bytes))
            .ok_or(CodestreamError::SizeOverflow)?;
        if stride < row_bytes || plane.len() < extent {
            return Err(invalid(
                None,
                Some(Marker::Siz),
                "irreversible HT plane stride or extent is too short",
            ));
        }
    }
    let mut analysed = reserved(planes.len())?;
    for (source, &stride) in planes.iter().zip(strides) {
        let mut plane = reserved(pixels)?;
        for y in 0..height as usize {
            for sample in
                source[y * stride..y * stride + row_bytes].chunks_exact(usize::from(bits / 8))
            {
                let value = if bits == 8 {
                    u16::from(sample[0])
                } else {
                    u16::from_le_bytes([sample[0], sample[1]])
                };
                plane.push(f32::from(value) - (1_u32 << (bits - 1)) as f32);
            }
        }
        analysed.push(plane);
    }
    analyse(width, height, &mut analysed)?;
    let (raw, _, _) = search(width, height, bits, &analysed, budget)?;
    if raw.len() > budget || budget - raw.len() > 32_usize.max(budget.div_ceil(500)) {
        return Err(unsupported(
            None,
            Some(Marker::Sot),
            UnsupportedConstruct::PacketDecode,
            "irreversible HT target rate is unattainable within the bounded non-padding tolerance",
        ));
    }
    Ok(raw)
}
fn byte_budget(pixels: usize, rate: f32) -> Result<usize> {
    let whole_bits = f64::from(rate) * pixels as f64;
    // Strictly below the cast boundary; do not rely on saturating float casts.
    if !rate.is_finite() || rate <= 0.0 || whole_bits < 8.0 || whole_bits >= usize::MAX as f64 {
        return Err(invalid(
            None,
            None,
            "irreversible HT rate must produce a finite positive representable byte budget",
        ));
    }
    Ok((whole_bits as usize) / 8)
}
pub(super) fn analyse(width: u32, height: u32, planes: &mut [Vec<f32>]) -> Result<()> {
    analyse_levels(width, height, planes, 2)
}
pub(super) fn analyse_levels(
    width: u32,
    height: u32,
    planes: &mut [Vec<f32>],
    levels: u8,
) -> Result<()> {
    let mut scratch = zeroed(2 * width.max(height) as usize, 0.0)?;
    for plane in planes {
        for level in 0..levels {
            let (w, h) = resolution_dimensions(width, height, levels, levels - level)?;
            let config = transform::Irreversible97Config {
                width: w as usize,
                height: h as usize,
                stride: width as usize,
                edges: transform::Irreversible97Edges::from_tile_origin(
                    0, 0, w as usize, h as usize,
                ),
            };
            transform::forward_irreversible_9_7(plane, config, &mut scratch)
                .map_err(|_| CodestreamError::SizeOverflow)?;
        }
    }
    Ok(())
}
// Also used by the historical observation probe: it retains unsuccessful
// complete trials for diagnosis, while encode_planar enforces the success gate.
pub(super) fn search(
    width: u32,
    height: u32,
    bits: u8,
    planes: &[Vec<f32>],
    budget: usize,
) -> Result<(Vec<u8>, u32, usize)> {
    let (tile, selected, visits) = search_tile(width, height, bits, planes, budget)?;
    Ok((tile.into_codestream()?, selected, visits))
}

pub(super) struct EncodedLossyTile {
    pub header: Vec<u8>,
    pub packets: Vec<u8>,
}
impl EncodedLossyTile {
    pub fn len(&self) -> usize {
        self.header.len() + self.packets.len() + 16
    }
    pub fn into_codestream(self) -> Result<Vec<u8>> {
        let mut output = self.header;
        output
            .try_reserve(self.packets.len() + 16)
            .map_err(|_| CodestreamError::allocation_failed())?;
        write_tile_part(&mut output, 0, &self.packets, true)?;
        Ok(output)
    }
}

pub(super) fn search_tile(
    width: u32,
    height: u32,
    bits: u8,
    planes: &[Vec<f32>],
    budget: usize,
) -> Result<(EncodedLossyTile, u32, usize)> {
    search_tile_levels(width, height, bits, planes, budget, 2)
}
pub(super) fn search_tile_levels(
    width: u32,
    height: u32,
    bits: u8,
    planes: &[Vec<f32>],
    budget: usize,
    levels: u8,
) -> Result<(EncodedLossyTile, u32, usize)> {
    let specs = decomp_subband_specs(width, height, levels)?;
    let mut quantized_planes = reserved(planes.len())?;
    for plane in planes {
        quantized_planes.push(zeroed(plane.len(), 0_i32)?);
    }
    let mut lower = 4096;
    let mut upper = 65535;
    let mut best = candidate(
        width,
        height,
        bits,
        planes,
        &specs,
        upper,
        &mut quantized_planes,
    )?
    .ok_or_else(resource_error)?;
    let mut selected = upper;
    let mut visits = 1;
    if best.len() > budget {
        return Ok((best, selected, visits));
    }
    while lower <= upper && visits < 17 {
        let midpoint = lower + (upper - lower) / 2;
        visits += 1;
        let Some(raw) = candidate(
            width,
            height,
            bits,
            planes,
            &specs,
            midpoint,
            &mut quantized_planes,
        )?
        else {
            lower = midpoint + 1;
            continue;
        };
        if raw.len() <= budget {
            if raw.len() > best.len() {
                best = raw;
                selected = midpoint;
            }
            upper = midpoint - 1;
        } else {
            lower = midpoint + 1;
        }
    }
    Ok((best, selected, visits))
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    width: u32,
    height: u32,
    bits_per_sample: u8,
    transformed_planes: &[Vec<f32>],
    specs: &[DecompSubbandSpec],
    coarseness: u32,
    quantized_planes: &mut [Vec<i32>],
) -> Result<Option<EncodedLossyTile>> {
    let levels = u8::try_from((specs.len() - 1) / 3).map_err(|_| resource_error())?;
    let octave = coarseness / 2048;
    let mantissa = u16::try_from(coarseness % 2048).map_err(|_| CodestreamError::SizeOverflow)?;
    let base_exponent = 31_u8
        .checked_sub(u8::try_from(octave).map_err(|_| CodestreamError::SizeOverflow)?)
        .ok_or(CodestreamError::SizeOverflow)?;
    let qcd_steps = specs
        .iter()
        .map(|spec| {
            let gain = match spec.kind {
                PacketSubbandKind::LowLow => 0,
                PacketSubbandKind::HighLow | PacketSubbandKind::LowHigh => 1,
                PacketSubbandKind::HighHigh => 2,
            };
            transform::IrreversibleQuantizationStep::new(
                base_exponent
                    .checked_add(gain)
                    .ok_or(CodestreamError::SizeOverflow)?,
                mantissa,
            )
            .map_err(|_| CodestreamError::SizeOverflow)
        })
        .collect::<Result<Vec<_>>>()?;
    for step in &qcd_steps {
        let decoder_available_bitplanes = IRREVERSIBLE_QCD_GUARD_BITS
            .checked_add(step.exponent)
            .and_then(|value| value.checked_sub(1))
            .ok_or(CodestreamError::SizeOverflow)?;
        if decoder_available_bitplanes > CLASSIC_COMPONENT_MAX_MAGNITUDE_BITPLANES {
            return Ok(None);
        }
    }
    let available_bitplanes = qcd_steps
        .iter()
        .map(|step| {
            IRREVERSIBLE_QCD_GUARD_BITS
                .checked_add(step.exponent)
                .and_then(|value| value.checked_sub(1))
                .ok_or(CodestreamError::SizeOverflow)
        })
        .collect::<Result<Vec<_>>>()?;
    let stride = usize::try_from(width).map_err(|_| CodestreamError::SizeOverflow)?;
    for (source, quantized) in transformed_planes.iter().zip(quantized_planes.iter_mut()) {
        for (spec, step) in specs.iter().zip(&qcd_steps) {
            let gain = match spec.kind {
                PacketSubbandKind::LowLow => 0,
                PacketSubbandKind::HighLow | PacketSubbandKind::LowHigh => 1,
                PacketSubbandKind::HighHigh => 2,
            };
            let delta = step
                .delta(bits_per_sample, gain)
                .map_err(|_| CodestreamError::SizeOverflow)?;
            for y in 0..usize::try_from(spec.height).map_err(|_| CodestreamError::SizeOverflow)? {
                let row = usize::try_from(spec.y)
                    .map_err(|_| CodestreamError::SizeOverflow)?
                    .checked_add(y)
                    .and_then(|value| value.checked_mul(stride))
                    .and_then(|value| value.checked_add(usize::try_from(spec.x).ok()?))
                    .ok_or(CodestreamError::SizeOverflow)?;
                let width =
                    usize::try_from(spec.width).map_err(|_| CodestreamError::SizeOverflow)?;
                for x in 0..width {
                    let value = source[row + x];
                    let scaled_magnitude = value.abs() / delta;
                    if scaled_magnitude > i32::MAX as f32 {
                        return Err(CodestreamError::SizeOverflow);
                    }
                    let magnitude = scaled_magnitude as i32;
                    if magnitude >= (1 << 17) {
                        return Ok(None);
                    }
                    quantized[row + x] = if value.is_sign_negative() {
                        -magnitude
                    } else {
                        magnitude
                    };
                }
            }
        }
    }

    let plane_refs = quantized_planes
        .iter()
        .map(Vec::as_slice)
        .collect::<Vec<_>>();
    let mut segments = Vec::new();
    let mut component_subbands = Vec::with_capacity(plane_refs.len());
    for plane in &plane_refs {
        let mut subbands = Vec::new();
        for (spec, depth) in specs.iter().zip(&available_bitplanes) {
            subbands.push(encode_ht_decomp_subband(
                width,
                plane,
                *spec,
                *depth,
                &mut segments,
            )?);
        }
        component_subbands.push(subbands);
    }
    let capacity = native_decomp_packet_capacity_hint(&component_subbands, &segments)?;
    if capacity > MAX_CODESTREAM_BYTES {
        return Err(resource_error());
    }
    let mut packet = reserved(capacity)?;
    write_native_decomp_packets(&mut packet, levels, &component_subbands, &segments)?;
    let mut codestream = reserved(128)?;
    write_irreversible_main_header(
        &mut codestream,
        width,
        height,
        bits_per_sample,
        u16::try_from(plane_refs.len()).map_err(|_| CodestreamError::SizeOverflow)?,
        false,
        levels,
        &qcd_steps,
        true,
    )?;
    if codestream.len() + packet.len() + 16 > MAX_CODESTREAM_BYTES {
        return Err(resource_error());
    }
    Ok(Some(EncodedLossyTile {
        header: codestream,
        packets: packet,
    }))
}

fn selected_transform(codestream: &Codestream) -> bool {
    codestream.kind == CodestreamKind::Htj2k
        && codestream.coding_style.is_some_and(|style| {
            style.transform == WaveletTransform::Irreversible97 && style.decomposition_levels == 2
        })
}

fn envelope(input: &[u8], parsed: &Codestream) -> Result<bool> {
    if !selected_transform(parsed) {
        return Ok(false);
    }
    // The encoder's limits bound its profile alone: the general Part 1 path,
    // which has limits of its own, serves a codestream outside them.
    if dimensions(
        parsed.image_width(),
        parsed.image_height(),
        usize::from(parsed.siz.component_count()),
    )
    .is_err()
        || input.len() > MAX_CODESTREAM_BYTES
    {
        return Ok(false);
    }
    let siz = &parsed.siz;
    let style = parsed.coding_style.ok_or(CodestreamError::SizeOverflow)?;
    let Some(first) = siz.components.first() else {
        return Ok(false);
    };
    if siz.capabilities != 0x4000
        || siz.image_origin_x != 0
        || siz.image_origin_y != 0
        || siz.tile_origin_x != 0
        || siz.tile_origin_y != 0
        || siz.tile_width != siz.reference_grid_width
        || siz.tile_height != siz.reference_grid_height
        || !matches!(first.bits_per_sample, 8 | 16)
        || siz.components.iter().any(|c| {
            c.bits_per_sample != first.bits_per_sample
                || c.signed
                || c.horizontal_separation != 1
                || c.vertical_separation != 1
        })
        || style.entropy_coder != EntropyCoder::HtBlockCoding
        || style.multiple_component_transform
        || style.sop_markers
        || style.eph_markers
        || style.precincts_declared
        || style.layers != 1
        || style.progression_order != ProgressionOrder::Lrcp
        || style.code_block_style != 0x40
        || style.code_block_width_exponent != 6
        || style.code_block_height_exponent != 6
        || parsed
            .capability
            .as_ref()
            .is_none_or(|cap| cap.pcap != 0x20000 || cap.part15.is_none_or(|part| part.raw != 0x2a))
        || parsed.tiles.len() != 1
        || parsed.tiles[0].tile_index != 0
        || parsed.tiles[0].tile_part_index != 0
        || parsed.tiles[0].tile_part_count != Some(1)
    {
        return Ok(false);
    }
    // No override, progression, ROI, relocation or optional-marker expansion.
    let expected = [
        Marker::Siz,
        Marker::Cap,
        Marker::Cod,
        Marker::Qcd,
        Marker::Sot,
        Marker::Sod,
        Marker::Eoc,
    ];
    if parsed.markers.len() != expected.len()
        || !parsed
            .markers
            .iter()
            .zip(expected)
            .all(|(m, expected)| m.marker == expected)
    {
        return Ok(false);
    }
    let qcd = &parsed.markers[3];
    let data = checked_slice(input, qcd.data_offset, qcd.data_len)?;
    if data.len() != 15 || data[0] != 0x62 {
        return Ok(false);
    }
    let base = u16::from_be_bytes([data[1], data[2]]);
    let exponent = (base >> 11) as u8;
    let mantissa = base & 0x7ff;
    // Exactly the selected scalar-step family, including decoder-safe widths.
    for (pair, gain) in data[1..]
        .as_chunks::<2>()
        .0
        .iter()
        .zip([0, 1, 1, 2, 1, 1, 2])
    {
        let value = u16::from_be_bytes([pair[0], pair[1]]);
        let Some(expected) = exponent.checked_add(gain) else {
            return Ok(false);
        };
        if expected + 2 > 30 || value >> 11 != u16::from(expected) || value & 0x7ff != mantissa {
            return Ok(false);
        }
    }
    Ok(true)
}

fn prepare(
    input: &[u8],
    parsed: Codestream,
) -> Result<Option<PreparedHtj2kReducedComponentDecode>> {
    if !envelope(input, &parsed)? {
        return Ok(None);
    }
    validate_part15_packet_signalling(input, &parsed)?;
    classify_htj2k_profile_markers(&parsed, true, false)
        .map_err(Htj2kLosslessProfileDiagnostic::into_error)?;
    let style = uniform_effective_coding_style(&parsed)?;
    ht_decode_candidate_with_transform_permission(&parsed, true)
        .and_then(core::result::Result::ok)
        .ok_or_else(resource_error)?;
    let (tile_rect, payload) = single_part1_profile_tile(input, &parsed)?;
    let contributions = parse_default_precinct_lrcp_packets(input, &parsed, tile_rect, payload)?;
    classify_htonly_native_packet_mechanisms(&contributions)
        .map_err(Htj2kLosslessProfileDiagnostic::into_error)?;
    if contributions.iter().any(|c| {
        c.coding_passes != 1
            || c.expanded_ht_coding_sets
                .as_ref()
                .is_some_and(|sets| sets.len() != 1)
            || c.available_bitplanes > 30
    }) {
        return Err(unsupported(
            None,
            Some(Marker::Sod),
            UnsupportedConstruct::HtBlockDecode,
            "irreversible full-image HT requires one cleanup pass per included block",
        ));
    }
    Ok(Some(PreparedHtj2kReducedComponentDecode {
        coding_style: style,
        tile_rect,
        contributions,
        request: Htj2kReducedComponentDecodeRequest {
            component_index: 0,
            discard_levels: 0,
        },
        output_width: tile_rect.width,
        output_height: tile_rect.height,
    }))
}

/// Prepare component zero from the bounded unsigned U16 greyscale encoder
/// profile at exactly one or two discarded resolution levels.
///
/// This reuses the complete full-image envelope and packet admission before
/// reducing the retained packet set and checked output geometry. It does not
/// admit JPH wrapping, other sample formats, component selections or discard
/// counts.
pub fn prepare_reduced_component_decode(
    input: &[u8],
    request: Htj2kReducedComponentDecodeRequest,
) -> Result<Option<PreparedHtj2kReducedComponentDecode>> {
    let parsed = parse(input)?;
    if parsed.kind != CodestreamKind::Htj2k {
        return Ok(None);
    }
    if !envelope(input, &parsed)? {
        return Ok(None);
    }
    if request.component_index != 0 || !matches!(request.discard_levels, 1 | 2) {
        return Err(unsupported(
            None,
            Some(Marker::Cod),
            UnsupportedConstruct::ComponentCount,
            "reduced irreversible HT encoder output selects component zero at exactly one or two discarded resolution levels",
        ));
    }
    if parsed.siz.component_count() != 1
        || parsed.siz.components.first().is_none_or(|component| {
            component.bits_per_sample != 16
                || component.signed
                || component.horizontal_separation != 1
                || component.vertical_separation != 1
        })
    {
        return Err(unsupported(
            None,
            Some(Marker::Siz),
            UnsupportedConstruct::ComponentSampling,
            "reduced irreversible HT encoder output requires one unsigned U16 unit-sampled component",
        ));
    }

    let Some(mut prepared) = prepare(input, parsed)? else {
        return Ok(None);
    };
    let (retained_resolution, output_width, output_height, _) =
        htj2k_reduced_component_output_geometry(
            prepared.tile_rect.width,
            prepared.tile_rect.height,
            prepared.coding_style.decomposition_levels,
            request,
        )?;
    prepared
        .contributions
        .retain(|contribution| contribution.resolution <= retained_resolution);
    prepared.request = request;
    prepared.output_width = output_width;
    prepared.output_height = output_height;
    Ok(Some(prepared))
}

/// Classify the exact full-image irreversible profile, including packet grammar.
/// Entropy payload validity is established by decode, not by support inspection.
pub fn is_profile(input: &[u8], parsed: &Codestream) -> bool {
    envelope(input, parsed).is_ok_and(|admitted| admitted)
        && prepare(input, parsed.clone()).is_ok_and(|plan| plan.is_some())
}

/// [`is_profile`], except that storage that could not be had while
/// classifying is an error and not a refusal.
///
/// # Errors
/// [`CodestreamError::is_allocation_failure`] alone.
pub fn try_is_profile(input: &[u8], parsed: &Codestream) -> Result<bool> {
    match envelope(input, parsed).and_then(|admitted| match admitted {
        true => prepare(input, parsed.clone()),
        false => Ok(None),
    }) {
        Ok(None) => Ok(false),
        prepared => admits(prepared),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut encoded = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            write!(encoded, "{byte:02x}").unwrap();
        }
        encoded
    }

    fn encoded() -> Vec<u8> {
        let source = crate::ht_lossy_test_support::source(257, 193, 8, 3, 0);
        let planes = source
            .iter()
            .map(|p| p.iter().map(|&v| v as u8).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        encode_planar(
            257,
            193,
            8,
            &planes.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            &[257; 3],
            2.0,
        )
        .unwrap()
    }

    fn rejects(bytes: &[u8]) {
        if let Ok(parsed) = parse(bytes) {
            assert!(!is_profile(bytes, &parsed));
        }
    }

    fn crop_u16(plane: &[u8], plane_width: u32, region: TileRegionRequest) -> Vec<u8> {
        let row_bytes = usize::try_from(region.width).unwrap() * 2;
        let mut cropped = Vec::with_capacity(row_bytes * usize::try_from(region.height).unwrap());
        for y in region.y..region.y + region.height {
            let start = (usize::try_from(y).unwrap() * usize::try_from(plane_width).unwrap()
                + usize::try_from(region.x).unwrap())
                * 2;
            cropped.extend_from_slice(&plane[start..start + row_bytes]);
        }
        cropped
    }

    fn encode_u16_grey(width: u32, height: u32, pattern: u32, rate: f32) -> Vec<u8> {
        let source = crate::ht_lossy_test_support::source(width, height, 16, 1, pattern)
            .pop()
            .unwrap();
        let bytes = source
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>();
        encode_planar(
            width,
            height,
            16,
            &[bytes.as_slice()],
            &[width as usize * 2],
            rate,
        )
        .unwrap()
    }

    #[test]
    fn large_noise_packets_exceed_capacity_hint_without_changing_calibrated_bytes() {
        let source = crate::ht_lossy_test_support::source(1024, 1024, 16, 3, 1);
        let mut planes = source
            .iter()
            .map(|plane| {
                plane
                    .iter()
                    .map(|&sample| f32::from(sample) - 32768.0)
                    .collect()
            })
            .collect::<Vec<Vec<f32>>>();
        analyse(1024, 1024, &mut planes).unwrap();
        let specs = decomp_subband_specs(1024, 1024, 2).unwrap();
        let mut quantized = vec![vec![0; 1024 * 1024]; 3];
        // Retained 2/4-bpp candidates exercise the actual large-shape writer
        // without repeating all seventeen search visits in the ordinary suite.
        for (coarseness, expected_header_bytes, expected_packet_bytes, expected_hash) in [
            (
                61689,
                1557,
                261857,
                "dfd296ef4947f06c5cd495de7438c557e04e8e541edd7d4f7ec1fb0218132c72",
            ),
            (
                60344,
                1950,
                524171,
                "728142639df1c29863df3a450b133fc86c3aea587f992f38a99079bc70c5ce6b",
            ),
        ] {
            let raw = candidate(1024, 1024, 16, &planes, &specs, coarseness, &mut quantized)
                .unwrap()
                .unwrap()
                .into_codestream()
                .unwrap();
            let parsed = parse(&raw).unwrap();
            let (rect, payload) = single_part1_profile_tile(&raw, &parsed).unwrap();
            let contributions =
                parse_default_precinct_lrcp_packets(&raw, &parsed, rect, payload).unwrap();
            let body_bytes = contributions
                .iter()
                .map(|block| block.codeword_len)
                .sum::<usize>();
            let header_bytes = payload.len() - body_bytes;
            assert_eq!(header_bytes, expected_header_bytes);
            assert_eq!(payload.len(), expected_packet_bytes);
            // Seven subbands per component supplied only 21 * 64 header bytes
            // in the original capacity hint, so both streams require growth.
            assert!(header_bytes > 3 * 7 * 64);
            assert_eq!(sha256_hex(&raw), expected_hash);
            assert!(is_profile(&raw, &parsed));
        }
    }

    #[test]
    fn resource_rate_and_plane_preflight_precedes_working_allocation() {
        for rate in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -1.0,
            f32::MIN_POSITIVE,
            f32::MAX,
        ] {
            assert!(byte_budget(257 * 193, rate).is_err());
            assert!(encode_planar(257, 193, 8, &[&[]], &[257], rate).is_err());
        }
        for (pixels, rate) in [(16, 0.5), (497, 1.1), (257 * 193, 1.001), (1_048_576, 4.0)] {
            assert_eq!(
                byte_budget(pixels, rate).unwrap(),
                ((f64::from(rate) * pixels as f64).floor() / 8.0).floor() as usize
            );
        }
        for (w, h) in [(4, 4), (8192, 128), (128, 8192), (1024, 1024)] {
            assert!(dimensions(w, h, 3).is_ok());
        }
        for (w, h) in [
            (3, 4),
            (4, 3),
            (8193, 4),
            (4, 8193),
            (8192, 129),
            (1025, 1024),
            (u32::MAX, u32::MAX),
        ] {
            assert!(encode_planar(w, h, 8, &[&[]], &[usize::MAX], 2.0).is_err());
        }
        for count in [0, 2, 4] {
            assert!(dimensions(4, 4, count).is_err());
        }
        for bits in [0, 1, 7, 9, 15, 17, 32] {
            assert!(encode_planar(4, 4, bits, &[&[]], &[4], 2.0).is_err());
        }
        for (plane, stride) in [
            (&[0_u8; 64][..], 3),
            (&[0_u8; 11][..], 4),
            (&[0_u8; 64][..], usize::MAX),
        ] {
            assert!(encode_planar(4, 4, 8, &[plane], &[stride], 16.0).is_err());
        }
        assert!(encode_planar(4, 4, 8, &[&[0; 16]], &[], 16.0).is_err());
        // Constant and minimum-size requests must not become padded successes.
        assert!(encode_planar(4, 4, 8, &[&[0; 16]], &[4], 4.0).is_err());
        assert!(encode_planar(257, 193, 8, &[&vec![128; 257 * 193]], &[257], 1.0).is_err());
    }

    #[test]
    fn exact_profile_rejects_marker_precision_grid_and_quantisation_neighbours() {
        let raw = encoded();
        let parsed = parse(&raw).unwrap();
        assert!(is_profile(&raw, &parsed));
        assert!(!is_htj2k_lossless_profile(&raw, &parsed));
        let cod = find_marker(&raw, 0, Marker::Cod).unwrap();
        let cap = find_marker(&raw, 0, Marker::Cap).unwrap();
        let qcd = find_marker(&raw, 0, Marker::Qcd).unwrap();
        let sot = find_marker(&raw, 0, Marker::Sot).unwrap();
        for (offset, value) in [
            (cod + 4, 2),
            (cod + 4, 4),
            (cod + 5, 1),
            (cod + 7, 2),
            (cod + 8, 1),
            (cod + 9, 1),
            (cod + 9, 3),
            (cod + 10, 3),
            (cod + 11, 3),
            (cod + 12, 0xc0),
            (cod + 13, 1),
            (cap + 8, 0x40),
            (cap + 9, 0x6a),
            (cap + 9, 0x2b),
            (qcd + 4, 0x42),
            (qcd + 4, 0x61),
            (qcd + 4, 0x60),
            (42, 6),
            (42, 8),
            (42, 0x87),
            (43, 2),
            (44, 2),
            (45, 15),
            (sot + 10, 1),
            (sot + 11, 2),
        ] {
            let mut bytes = raw.clone();
            bytes[offset] = value;
            rejects(&bytes);
        }
        // Unit origins and one exact tile are part of admission, even where legal.
        for (offset, value) in [
            (16, 1_u32),
            (20, 1),
            (24, 128),
            (28, 128),
            (32, 1),
            (36, 1),
            (8, 8193),
            (12, 8193),
            (8, 3),
            (8, 8192),
            (12, 8192),
        ] {
            let mut bytes = raw.clone();
            bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
            rejects(&bytes);
        }
        // Only the selected equal absolute-step family is accepted. A valid
        // but differently quantised orientation must not use this full route.
        let mut bytes = raw.clone();
        bytes[qcd + 8] ^= 1;
        rejects(&bytes);
        let mut bytes = raw.clone();
        for (index, gain) in [0_u16, 1, 1, 2, 1, 1, 2].into_iter().enumerate() {
            let value = ((27 + gain) << 11).to_be_bytes();
            bytes[qcd + 5 + index * 2..qcd + 7 + index * 2].copy_from_slice(&value);
        }
        rejects(&bytes); // HH would require 31 magnitude planes.
        for marker in [
            vec![0xff, 0x64, 0, 4, 0, 1],
            vec![0xff, 0x5e, 0, 5, 0, 0, 1],
            vec![0xff, 0x53, 0, 9, 0, 0, 2, 4, 4, 0x40, 0],
        ] {
            let mut bytes = raw.clone();
            bytes.splice(sot..sot, marker);
            rejects(&bytes);
        }
        // Main QCC and a tile QCD are rejected even if equivalent to default.
        let mut qcc = vec![0xff, 0x5d, 0, 18, 0];
        qcc.extend_from_slice(&raw[qcd + 4..qcd + 19]);
        let mut bytes = raw.clone();
        bytes.splice(sot..sot, qcc);
        rejects(&bytes);
        let mut bytes = raw.clone();
        let tile_qcd = raw[qcd..qcd + 19].to_vec();
        bytes.splice(sot + 12..sot + 12, tile_qcd);
        let length = u32::from_be_bytes(raw[sot + 6..sot + 10].try_into().unwrap()) + 19;
        bytes[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
        rejects(&bytes);
        for removed in [1, 2, 3, raw.len() / 2] {
            rejects(&raw[..raw.len() - removed]);
        }
        let mut oversized = raw.clone();
        oversized.resize(MAX_CODESTREAM_BYTES + 1, 0);
        assert!(!envelope(&oversized, &parsed).unwrap());
        assert!(!is_profile(&oversized, &parsed));
    }

    #[test]
    fn candidate_visits_and_coefficient_precision_limits_are_bounded() {
        let specs = decomp_subband_specs(4, 4, 2).unwrap();
        let mut quantized = vec![vec![0; 16]];
        let huge = vec![vec![f32::MAX; 16]];
        assert!(
            candidate(4, 4, 16, &huge, &specs, 4096, &mut quantized)
                .unwrap()
                .is_none()
        );
        let source = vec![vec![131072.0; 16]];
        // index 15*2048 resolves a unit absolute step for unsigned U16.
        assert!(
            candidate(4, 4, 16, &source, &specs, 15 * 2048, &mut quantized)
                .unwrap()
                .is_none()
        );
        let source = vec![vec![131071.0; 16]];
        assert!(
            candidate(4, 4, 16, &source, &specs, 15 * 2048, &mut quantized)
                .unwrap()
                .is_some()
        );
        let source = vec![vec![0.0; 16]];
        for budget in [1, 32, 128, 1024, usize::MAX] {
            let (_, _, visits) = search(4, 4, 8, &source, budget).unwrap();
            assert!(visits <= 17);
        }
    }
}
