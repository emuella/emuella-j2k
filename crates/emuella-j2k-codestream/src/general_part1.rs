//! General standard-derived Part 1 decode path.
//!
//! This path runs after every profile-scoped route and admits codestreams by
//! the constructs they use rather than by a fixed profile. The design, its
//! limits and its staging are documented in `docs/general-part1-decode.md`.
//!
//! Behaviour follows ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A, A.4.2 and A.6.1–A.6.6
//! (PDF pages 39–56) for the admitted marker segments; Annex B, B.6–B.12
//! (pages 86–100) for precincts, code-blocks, packet headers and progression,
//! including main-header POC volumes; Annex F, F.3 (pages 132–143) for the
//! reversible inverse wavelet transform; and Annex G, G.1.2 and G.2 (pages
//! 153–154) for the inverse DC level shift and inverse reversible component
//! transform.
//!
//! The current admission envelope is one tile in one tile-part with zero image
//! and tile origins, unit component sampling, classic Tier-1 coding, the
//! reversible 5-3 transform, one effective coding style across components,
//! no multiple component transform or the reversible component transform,
//! and 1- to 16-bit signed or unsigned components.

use super::*;

/// Upper bound on the decoded samples retained across all selected components.
///
/// Each component plane is separately bounded by
/// [`MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES`]. This aggregate bound keeps
/// the 32-bit reconstruction working set at or below 1 GiB.
pub const MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES: u64 =
    4 * MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES;

const PART2_CAPABILITIES_BIT: u16 = 0x8000;
const MAX_GENERAL_PART1_PRECISION: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GeneralPart1Plan {
    coding_style: CodingStyleMarker,
    tile_rect: TileRect,
}

/// True when the parsed codestream lies inside the general Part 1 admission
/// envelope. Admission does not decode packets; damaged packet data still
/// fails during decode with a typed error.
pub fn is_general_part1_profile(codestream: &Codestream) -> bool {
    admit(codestream).is_ok()
}

/// Explain why a parsed codestream is outside the general Part 1 envelope.
///
/// Returns `Ok(())` when it is admitted.
pub fn admit_general_part1(codestream: &Codestream) -> Result<()> {
    admit(codestream).map(|_| ())
}

/// Decode an admitted codestream to native component samples.
///
/// `components` selects component indices in output order; `None` selects
/// every component. `max_layers` bounds the quality layers consumed. Samples
/// use the same packing as the profile-scoped routes: one byte for up to
/// 8 bits and two little-endian bytes for 9 to 16 bits per component.
pub fn decode_general_part1(
    input: &[u8],
    components: Option<&[u16]>,
    max_layers: Option<u16>,
) -> Result<DecodedImage> {
    let codestream = parse(input)?;
    let plan = admit(&codestream)?;
    decode_admitted(input, &codestream, plan, components, max_layers)
}

fn admit(codestream: &Codestream) -> Result<GeneralPart1Plan> {
    if codestream.kind != CodestreamKind::J2k {
        return Err(general_unsupported(
            Some(Marker::Cap),
            UnsupportedConstruct::HtBlockDecode,
            "the general Part 1 path decodes classic Part 1 codestreams only",
        ));
    }
    let siz = &codestream.siz;
    if siz.capabilities & PART2_CAPABILITIES_BIT != 0 {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::Part2Capabilities,
            "Part 2 capabilities are outside the general Part 1 path",
        ));
    }
    if siz.image_origin_x != 0
        || siz.image_origin_y != 0
        || siz.tile_origin_x != 0
        || siz.tile_origin_y != 0
    {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::MarkerSegment,
            "non-zero image or tile origins are not yet admitted by the general Part 1 path",
        ));
    }
    for component in &siz.components {
        if component.horizontal_separation != 1 || component.vertical_separation != 1 {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::ComponentSampling,
                "component subsampling is not yet admitted by the general Part 1 path",
            ));
        }
        if component.bits_per_sample == 0 || component.bits_per_sample > MAX_GENERAL_PART1_PRECISION
        {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::SamplePrecision,
                "the general Part 1 path currently admits 1- to 16-bit components",
            ));
        }
    }
    reject_unadmitted_markers(codestream)?;

    let tile_rect = match tile_rects(codestream)?.as_slice() {
        [tile] => *tile,
        _ => {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::MultipleTiles,
                "multiple tiles are not yet admitted by the general Part 1 path",
            ));
        }
    };
    match codestream.tiles.as_slice() {
        [tile]
            if tile.tile_index == tile_rect.tile_index
                && tile.tile_part_index == 0
                && matches!(tile.tile_part_count, None | Some(1))
                && tile.payload_offset.is_some() => {}
        [_] => {
            return Err(general_unsupported(
                Some(Marker::Sot),
                UnsupportedConstruct::MarkerSegment,
                "the general Part 1 path requires the single tile in one complete tile-part",
            ));
        }
        _ => {
            return Err(general_unsupported(
                Some(Marker::Sot),
                UnsupportedConstruct::MultipleTiles,
                "multiple tile-parts are not yet admitted by the general Part 1 path",
            ));
        }
    }

    let coding_style = uniform_effective_coding_style(codestream)?;
    if coding_style.entropy_coder != EntropyCoder::ClassicTier1 {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::EntropyCoder,
            "the general Part 1 path decodes classic Tier-1 code-blocks only",
        ));
    }
    if !classic_tier1_code_block_style_supported(coding_style.code_block_style) {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::Tier1Decode,
            "the code-block style sets bits outside Part 1",
        ));
    }
    if coding_style.transform != WaveletTransform::Reversible53 {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::WaveletTransform,
            "the irreversible 9-7 transform is not yet admitted by the general Part 1 path",
        ));
    }
    if coding_style.layers == 0 {
        return Err(invalid(
            None,
            Some(Marker::Cod),
            "COD must declare at least one quality layer",
        ));
    }
    if coding_style.precincts_declared {
        let resolutions = usize::from(coding_style.decomposition_levels) + 1;
        let exponents = coding_style
            .precinct_exponents
            .get(..resolutions)
            .ok_or(CodestreamError::SizeOverflow)?;
        // Every resolution above the lowest halves its precinct into sub-band
        // coordinates, so a zero exponent there is not a valid partition.
        if exponents
            .iter()
            .skip(1)
            .any(|packed| packed & 0x0f == 0 || packed >> 4 == 0)
        {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "precinct exponents above resolution zero must be at least one",
            ));
        }
    }
    if coding_style.multiple_component_transform {
        let [first, second, third, ..] = siz.components.as_slice() else {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the reversible component transform requires at least three components",
            ));
        };
        if first.bits_per_sample != second.bits_per_sample
            || first.bits_per_sample != third.bits_per_sample
        {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the reversible component transform requires equal precision in components 0 to 2",
            ));
        }
    }

    let plane_samples = u64::from(tile_rect.width)
        .checked_mul(u64::from(tile_rect.height))
        .ok_or(CodestreamError::SizeOverflow)?;
    if plane_samples == 0 || plane_samples > MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path is bounded to 64 Mi samples per component",
        ));
    }
    Ok(GeneralPart1Plan {
        coding_style,
        tile_rect,
    })
}

/// Admit marker segments by where they occur. Tile-header coding, quantisation
/// and progression overrides, packed packet headers and region-of-interest
/// scaling are staged for later increments and are refused here.
fn reject_unadmitted_markers(codestream: &Codestream) -> Result<()> {
    let first_tile_offset = codestream
        .markers
        .iter()
        .find(|segment| segment.marker == Marker::Sot)
        .map_or(usize::MAX, |segment| segment.offset);
    for segment in &codestream.markers {
        let main_header = segment.offset < first_tile_offset;
        let refusal = match segment.marker {
            Marker::Soc
            | Marker::Siz
            | Marker::Sot
            | Marker::Sod
            | Marker::Eoc
            | Marker::Tlm
            | Marker::Plm
            | Marker::Plt
            | Marker::Com
            | Marker::Crg
            | Marker::Sop
            | Marker::Eph => None,
            Marker::Cod | Marker::Coc | Marker::Qcd | Marker::Qcc | Marker::Poc if main_header => {
                None
            }
            Marker::Cod | Marker::Coc | Marker::Qcd | Marker::Qcc | Marker::Poc => Some((
                UnsupportedConstruct::MarkerSegment,
                "tile-header coding, quantisation and progression markers are not yet admitted by the general Part 1 path",
            )),
            Marker::Ppm | Marker::Ppt => Some((
                UnsupportedConstruct::MarkerSegment,
                "packed packet headers are not yet admitted by the general Part 1 path",
            )),
            Marker::Rgn => Some((
                UnsupportedConstruct::MarkerSegment,
                "region-of-interest scaling is not yet admitted by the general Part 1 path",
            )),
            Marker::Cap | Marker::Prf | Marker::Cpf => Some((
                UnsupportedConstruct::MarkerSegment,
                "capability and profile declarations are outside the general Part 1 path",
            )),
            Marker::Unknown(code) if Marker::Unknown(code).is_reserved_parameterless() => None,
            Marker::Unknown(_) => Some((
                UnsupportedConstruct::MarkerSegment,
                "unknown marker segments are outside the general Part 1 path",
            )),
        };
        if let Some((construct, message)) = refusal {
            return Err(unsupported(
                Some(segment.offset),
                Some(segment.marker),
                construct,
                message,
            ));
        }
    }
    Ok(())
}

fn decode_admitted(
    input: &[u8],
    codestream: &Codestream,
    plan: GeneralPart1Plan,
    components: Option<&[u16]>,
    max_layers: Option<u16>,
) -> Result<DecodedImage> {
    let component_count = codestream.siz.component_count();
    let selected: Vec<u16> = match components {
        Some(indices) => indices.to_vec(),
        None => (0..component_count).collect(),
    };
    if selected.is_empty() {
        return Err(invalid(
            None,
            Some(Marker::Siz),
            "component selection must name at least one component",
        ));
    }
    if selected.iter().any(|index| *index >= component_count) {
        return Err(invalid(
            None,
            Some(Marker::Siz),
            "component selection exceeds the SIZ component count",
        ));
    }

    let rct = plan.coding_style.multiple_component_transform;
    let mut decode_set = selected.clone();
    if rct && selected.iter().any(|index| *index < 3) {
        decode_set.extend_from_slice(&[0, 1, 2]);
    }
    decode_set.sort_unstable();
    decode_set.dedup();

    let plane_samples = u64::from(plan.tile_rect.width)
        .checked_mul(u64::from(plan.tile_rect.height))
        .ok_or(CodestreamError::SizeOverflow)?;
    let aggregate = u64::try_from(decode_set.len())
        .ok()
        .and_then(|count| count.checked_mul(plane_samples))
        .ok_or(CodestreamError::SizeOverflow)?;
    if aggregate > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path is bounded to 256 Mi decoded samples per request",
        ));
    }

    let scope = CodestreamPacketScope::new(input, codestream, None);
    let mut workspace = Part1ComponentDecodeWorkspace::new();
    let planes = decode_multitile_tile_component_planes_selected(
        &scope,
        plan.coding_style,
        plan.tile_rect,
        &decode_set,
        &mut None,
        &mut workspace,
        max_layers,
        0,
        PacketOrganisationConfig::GENERAL_PART1,
    )?;
    if planes.len() != decode_set.len() {
        return Err(CodestreamError::SizeOverflow);
    }
    let mut planes: Vec<Option<Vec<i32>>> = planes.into_iter().map(Some).collect();

    if rct && decode_set.starts_with(&[0, 1, 2]) {
        let (y_plane, rest) = planes.split_at_mut(1);
        let (db_plane, dr_plane) = rest.split_at_mut(1);
        match (&mut y_plane[0], &mut db_plane[0], &mut dr_plane[0]) {
            (Some(y), Some(db), Some(dr)) => {
                transform::inverse_reversible_color_transform_bounded(y, db, dr).map_err(|_| {
                    invalid(
                        None,
                        Some(Marker::Cod),
                        "inverse reversible component transform overflowed",
                    )
                })?;
            }
            _ => return Err(CodestreamError::SizeOverflow),
        }
    }

    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(selected.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for (position, index) in selected.iter().enumerate() {
        let slot = decode_set
            .binary_search(index)
            .map_err(|_| CodestreamError::SizeOverflow)?;
        let repeated = selected[position + 1..].contains(index);
        let plane = if repeated {
            planes[slot].clone()
        } else {
            planes[slot].take()
        }
        .ok_or(CodestreamError::SizeOverflow)?;
        let component = codestream
            .siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        decoded.push(DecodedComponent {
            samples: component_samples_to_bytes(
                component.bits_per_sample,
                component.signed,
                plane,
            )?,
        });
    }

    let first = codestream
        .siz
        .components
        .get(usize::from(selected[0]))
        .ok_or(CodestreamError::SizeOverflow)?;
    Ok(DecodedImage {
        width: plan.tile_rect.width,
        height: plan.tile_rect.height,
        bits_per_sample: first.bits_per_sample,
        signed: first.signed,
        components: decoded,
    })
}

fn general_unsupported(
    marker: Option<Marker>,
    construct: UnsupportedConstruct,
    message: &'static str,
) -> CodestreamError {
    unsupported(None, marker, construct, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::general_part1_fixture::{
        SyntheticComponent, SyntheticPoc, SyntheticSpec, encode, synthetic_component,
    };

    const BYPASS: u8 = 0x01;
    const RESET: u8 = 0x02;
    const TERMALL: u8 = 0x04;
    const VCAUSAL: u8 = 0x08;
    const PTERM: u8 = 0x10;
    const SEGSYM: u8 = 0x20;

    fn packed(component: &SyntheticComponent) -> Vec<u8> {
        if component.bits_per_sample <= 8 {
            component.samples.iter().map(|value| *value as u8).collect()
        } else {
            component
                .samples
                .iter()
                .flat_map(|value| (*value as u16).to_le_bytes())
                .collect()
        }
    }

    fn components(spec: &SyntheticSpec, formats: &[(u8, bool)]) -> Vec<SyntheticComponent> {
        formats
            .iter()
            .enumerate()
            .map(|(index, (bits, signed))| {
                synthetic_component(*bits, *signed, spec.width, spec.height, index as u32 + 1)
            })
            .collect()
    }

    fn assert_round_trip(spec: &SyntheticSpec, formats: &[(u8, bool)]) -> Vec<u8> {
        let originals = components(spec, formats);
        let bytes = encode(spec, &originals);
        let decoded = decode_general_part1(&bytes, None, None)
            .unwrap_or_else(|error| panic!("{spec:?}: {error}"));
        assert_eq!((decoded.width, decoded.height), (spec.width, spec.height));
        assert_eq!(decoded.components.len(), originals.len());
        for (index, (decoded, original)) in decoded.components.iter().zip(&originals).enumerate() {
            assert!(
                decoded.samples == packed(original),
                "component {index} differs for {spec:?}"
            );
        }
        bytes
    }

    fn base() -> SyntheticSpec {
        let mut spec = SyntheticSpec::new(37, 29);
        spec.decomposition_levels = 3;
        spec.code_block_exponents = (3, 2);
        spec.layers = 3;
        spec
    }

    fn explicit_precincts(spec: &mut SyntheticSpec) {
        spec.precincts = Some(vec![(2, 3), (3, 2), (3, 3), (4, 4)]);
    }

    const ORDERS: [ProgressionOrder; 5] = [
        ProgressionOrder::Lrcp,
        ProgressionOrder::Rlcp,
        ProgressionOrder::Rpcl,
        ProgressionOrder::Pcrl,
        ProgressionOrder::Cprl,
    ];

    #[test]
    fn every_progression_order_round_trips_with_default_and_explicit_precincts() {
        for progression in ORDERS {
            for explicit in [false, true] {
                let mut spec = base();
                spec.progression = progression;
                if explicit {
                    explicit_precincts(&mut spec);
                }
                assert_round_trip(&spec, &[(8, false), (8, false)]);
            }
        }
    }

    #[test]
    fn main_header_poc_volumes_round_trip() {
        let mut spec = base();
        explicit_precincts(&mut spec);
        spec.pocs = vec![
            SyntheticPoc {
                resolution_start: 0,
                component_start: 1,
                layer_end: 1,
                resolution_end: 2,
                component_end: 2,
                progression: ProgressionOrder::Rpcl,
            },
            SyntheticPoc {
                resolution_start: 0,
                component_start: 0,
                layer_end: 2,
                resolution_end: 4,
                component_end: 2,
                progression: ProgressionOrder::Pcrl,
            },
            SyntheticPoc {
                resolution_start: 0,
                component_start: 0,
                layer_end: 3,
                resolution_end: 4,
                component_end: 2,
                progression: ProgressionOrder::Cprl,
            },
        ];
        let bytes = assert_round_trip(&spec, &[(8, false), (10, false)]);
        assert!(!is_algorithmic_baseline_profile(&bytes));
    }

    #[test]
    fn layer_counts_round_trip() {
        for layers in [1, 2, 7] {
            let mut spec = base();
            spec.layers = layers;
            assert_round_trip(&spec, &[(8, false)]);
        }
    }

    #[test]
    fn sop_and_eph_markers_round_trip() {
        for (sop, eph) in [(true, false), (false, true), (true, true)] {
            let mut spec = base();
            spec.sop = sop;
            spec.eph = eph;
            spec.progression = ProgressionOrder::Rpcl;
            explicit_precincts(&mut spec);
            let bytes = assert_round_trip(&spec, &[(8, false), (8, false)]);
            assert!(!is_algorithmic_baseline_profile(&bytes));
        }
    }

    #[test]
    fn every_code_block_style_round_trips() {
        let styles = [
            0,
            BYPASS,
            RESET,
            TERMALL,
            VCAUSAL,
            PTERM,
            SEGSYM,
            BYPASS | TERMALL,
            BYPASS | PTERM,
            BYPASS | RESET | TERMALL | VCAUSAL | PTERM | SEGSYM,
        ];
        for style in styles {
            let mut spec = base();
            spec.code_block_style = style;
            spec.layers = 4;
            assert_round_trip(&spec, &[(12, false)]);
        }
    }

    #[test]
    fn component_counts_and_reversible_component_transform_round_trip() {
        let mut spec = base();
        assert_round_trip(&spec, &[(8, false)]);
        assert_round_trip(&spec, &[(8, false); 5]);
        spec.reversible_component_transform = true;
        assert_round_trip(&spec, &[(8, false); 3]);
        assert_round_trip(&spec, &[(12, false), (12, false), (12, false), (5, true)]);
        assert_round_trip(&spec, &[(9, true), (9, true), (9, true)]);
    }

    #[test]
    fn signed_and_unsigned_precisions_up_to_sixteen_bits_round_trip() {
        let mut spec = base();
        spec.decomposition_levels = 2;
        for bits in [1, 2, 7, 8, 9, 13, 16] {
            for signed in [false, true] {
                assert_round_trip(&spec, &[(bits, signed)]);
            }
        }
        spec.component_qcc = true;
        spec.redundant_coc = true;
        assert_round_trip(&spec, &[(1, false), (8, true), (12, false), (16, true)]);
    }

    #[test]
    fn degenerate_geometry_round_trips() {
        for (width, height, levels) in [(1, 1, 0), (1, 9, 3), (9, 1, 3), (5, 3, 5), (64, 64, 0)] {
            let mut spec = SyntheticSpec::new(width, height);
            spec.decomposition_levels = levels;
            spec.layers = 2;
            assert_round_trip(&spec, &[(8, false)]);
        }
    }

    #[test]
    fn component_selection_follows_requested_order_through_rct() {
        let mut spec = base();
        spec.reversible_component_transform = true;
        let originals = components(&spec, &[(8, false), (8, false), (8, false), (8, false)]);
        let bytes = encode(&spec, &originals);
        let decoded = decode_general_part1(&bytes, Some(&[3, 2, 0]), None).unwrap();
        let samples: Vec<_> = decoded.components.into_iter().map(|c| c.samples).collect();
        assert_eq!(
            samples,
            vec![
                packed(&originals[3]),
                packed(&originals[2]),
                packed(&originals[0])
            ]
        );
        assert!(decode_general_part1(&bytes, Some(&[4]), None).is_err());
    }

    fn first_marker(bytes: &[u8], marker: u16) -> usize {
        let codestream = parse(bytes).unwrap();
        codestream
            .markers
            .iter()
            .find(|segment| segment.marker.code() == marker)
            .unwrap()
            .offset
    }

    fn insert_main_header(bytes: &[u8], segment: &[u8]) -> Vec<u8> {
        let at = first_marker(bytes, 0xff90);
        [&bytes[..at], segment, &bytes[at..]].concat()
    }

    fn insert_tile_header(bytes: &[u8], segment: &[u8]) -> Vec<u8> {
        let sot = first_marker(bytes, 0xff90);
        let mut out = [&bytes[..sot + 12], segment, &bytes[sot + 12..]].concat();
        let length = u32::from_be_bytes(out[sot + 6..sot + 10].try_into().unwrap());
        out[sot + 6..sot + 10].copy_from_slice(&(length + segment.len() as u32).to_be_bytes());
        out
    }

    fn assert_refused(bytes: &[u8], construct: UnsupportedConstruct) {
        let codestream = parse(bytes).unwrap();
        assert!(!is_general_part1_profile(&codestream));
        match decode_general_part1(bytes, None, None) {
            Err(CodestreamError::Unsupported {
                construct: found, ..
            }) => assert_eq!(found, construct),
            other => panic!("expected unsupported {construct:?}, got {other:?}"),
        }
    }

    #[test]
    fn staged_constructs_are_refused_with_typed_errors() {
        let spec = base();
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        assert!(is_general_part1_profile(&parse(&bytes).unwrap()));

        let rgn = [0xff, 0x5e, 0x00, 0x05, 0x00, 0x00, 0x02];
        assert_refused(
            &insert_main_header(&bytes, &rgn),
            UnsupportedConstruct::MarkerSegment,
        );
        let ppm = [0xff, 0x60, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00];
        assert_refused(
            &insert_main_header(&bytes, &ppm),
            UnsupportedConstruct::MarkerSegment,
        );
        let tile_cod_start = first_marker(&bytes, 0xff52);
        let length = usize::from(u16::from_be_bytes([
            bytes[tile_cod_start + 2],
            bytes[tile_cod_start + 3],
        ]));
        let cod = bytes[tile_cod_start..tile_cod_start + 2 + length].to_vec();
        assert_refused(
            &insert_tile_header(&bytes, &cod),
            UnsupportedConstruct::MarkerSegment,
        );

        let siz = first_marker(&bytes, 0xff51);
        let mut origin = bytes.clone();
        // Move the image origin and widen the reference grid to match.
        origin[siz + 14..siz + 18].copy_from_slice(&1_u32.to_be_bytes());
        origin[siz + 6..siz + 10].copy_from_slice(&38_u32.to_be_bytes());
        origin[siz + 22..siz + 26].copy_from_slice(&38_u32.to_be_bytes());
        assert_refused(&origin, UnsupportedConstruct::MarkerSegment);

        let samples = vec![17_u8; 64 * 48];
        let tiled = encode_grayscale_u8_two_decomp_multitile(
            GrayscaleU8Encode {
                width: 64,
                height: 48,
                samples: &samples,
                stride_bytes: 64,
            },
            TileSize {
                width: 32,
                height: 32,
            },
        )
        .unwrap();
        assert_refused(&tiled, UnsupportedConstruct::MultipleTiles);

        let mut irreversible = bytes.clone();
        let cod_offset = first_marker(&bytes, 0xff52);
        irreversible[cod_offset + 13] = 0;
        assert!(decode_general_part1(&irreversible, None, None).is_err());
        assert!(!parse(&irreversible).is_ok_and(|parsed| is_general_part1_profile(&parsed)));
    }

    #[test]
    fn truncated_and_damaged_packet_data_fail_closed() {
        let mut spec = base();
        spec.sop = true;
        spec.eph = true;
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        let sod = first_marker(&bytes, 0xff93) + 2;
        for cut in [sod + 1, sod + 7, bytes.len() / 2, bytes.len() - 3] {
            let mut truncated = bytes[..cut].to_vec();
            truncated.extend_from_slice(&[0xff, 0xd9]);
            assert!(decode_general_part1(&truncated, None, None).is_err());
        }
        let mut damaged = bytes.clone();
        damaged[sod] ^= 0xff;
        damaged[sod + 1] ^= 0xff;
        assert!(decode_general_part1(&damaged, None, None).is_err());
    }
}
