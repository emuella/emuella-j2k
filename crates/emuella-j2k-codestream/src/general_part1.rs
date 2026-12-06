//! General standard-derived Part 1 decode path.
//!
//! This path runs after every profile-scoped route and admits codestreams by
//! the constructs they use rather than by a fixed profile. The design, its
//! limits and its staging are documented in `docs/general-part1-decode.md`.
//!
//! Behaviour follows ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A, A.4.2 and A.6.1–A.6.6
//! (PDF pages 39–56) for the admitted marker segments; Annex B, B.2–B.12
//! (pages 79–100) for the reference grid, tile-components, precincts,
//! code-blocks, packet headers and progression, including main-header POC
//! volumes; Annex E, E.1 (pages 129–130) for scalar dequantisation; Annex F,
//! F.3 (pages 132–143) for the inverse wavelet transforms at any
//! tile-component origin; and Annex G (pages 153–155) for the inverse DC level
//! shift and the inverse reversible and irreversible component transforms.
//!
//! The current admission envelope is one tile in one tile-part at any image
//! and tile origin, any component sampling, classic Tier-1 coding, the
//! reversible 5-3 or irreversible 9-7 transform, one effective coding style
//! across components, no multiple component transform or the transform that
//! matches the wavelet, and 1- to 16-bit signed or unsigned components.

use super::*;

/// Upper bound on the decoded samples retained across all selected components.
///
/// Each component plane is separately bounded by the native Part 1 limit of
/// 64 Mi samples. This aggregate bound keeps the 32-bit reconstruction
/// working set at or below 1 GiB.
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
/// 8 bits and two little-endian bytes for 9 to 16 bits per component. Each
/// component plane holds that component's tile-component samples in raster
/// order, so a subsampled component is smaller than the image, whose
/// reference-grid width and height the result reports.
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
    for component in &siz.components {
        if component.horizontal_separation == 0 || component.vertical_separation == 0 {
            return Err(invalid(
                None,
                Some(Marker::Siz),
                "SIZ component separations must be non-zero",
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
                "the multiple component transform requires at least three components",
            ));
        };
        if first.bits_per_sample != second.bits_per_sample
            || first.bits_per_sample != third.bits_per_sample
        {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the multiple component transform requires equal precision in components 0 to 2",
            ));
        }
        let sampling = |component: &ComponentParameters| {
            (
                component.horizontal_separation,
                component.vertical_separation,
            )
        };
        if sampling(first) != sampling(second) || sampling(first) != sampling(third) {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the multiple component transform requires equal sampling in components 0 to 2",
            ));
        }
    }

    for index in 0..siz.component_count() {
        let plane_samples = tile_component_samples(siz, tile_rect, index, coding_style)?;
        if plane_samples == 0 || plane_samples > MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::PacketDecode,
                "the general Part 1 path decodes 1 to 64 Mi samples per component",
            ));
        }
    }
    Ok(GeneralPart1Plan {
        coding_style,
        tile_rect,
    })
}

fn tile_component_samples(
    siz: &SizMarker,
    tile_rect: TileRect,
    index: u16,
    coding_style: CodingStyleMarker,
) -> Result<u64> {
    let topology = Part1PrecinctTopology::new(siz, tile_rect, index, coding_style)?;
    topology
        .tile_component
        .width()
        .checked_mul(topology.tile_component.height())
        .ok_or(CodestreamError::SizeOverflow)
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
    let siz = &codestream.siz;
    let component_count = siz.component_count();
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

    let coding_style = plan.coding_style;
    let component_transform = coding_style.multiple_component_transform;
    let mut decode_set = selected.clone();
    if component_transform && selected.iter().any(|index| *index < 3) {
        decode_set.extend_from_slice(&[0, 1, 2]);
    }
    decode_set.sort_unstable();
    decode_set.dedup();

    let mut topologies = Vec::new();
    topologies
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    let mut aggregate = 0_u64;
    for index in &decode_set {
        let topology = Part1PrecinctTopology::new(siz, plan.tile_rect, *index, coding_style)?;
        aggregate = topology
            .tile_component
            .width()
            .checked_mul(topology.tile_component.height())
            .and_then(|samples| aggregate.checked_add(samples))
            .ok_or(CodestreamError::SizeOverflow)?;
        topologies.push(topology);
    }
    if aggregate > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path is bounded to 256 Mi decoded samples per request",
        ));
    }

    let scope = CodestreamPacketScope::new(input, codestream, None);
    let payload = scope.tile_payload_spans(plan.tile_rect)?;
    let parsed = parse_default_precinct_packets_in_scope(
        &scope,
        plan.tile_rect,
        &payload,
        max_layers,
        Some(coding_style.decomposition_levels),
        Some(&decode_set),
        PacketOrganisationConfig::GENERAL_PART1,
        HtCodingSetRetention::Complete,
    )?;
    let geometry = ComponentGeometry {
        decode_set: &decode_set,
        topologies: &topologies,
    };
    let transformed = component_transform && decode_set.starts_with(&[0, 1, 2]);
    let mut samples = match coding_style.transform {
        WaveletTransform::Reversible53 => {
            let mut planes =
                reconstruct_reversible(&payload, coding_style, geometry, &parsed.contributions)?;
            if transformed {
                let [y, db, dr, ..] = planes.as_mut_slice() else {
                    return Err(CodestreamError::SizeOverflow);
                };
                transform::inverse_reversible_color_transform(y, db, dr).map_err(|_| {
                    invalid(
                        None,
                        Some(Marker::Cod),
                        "inverse reversible component transform overflowed",
                    )
                })?;
            }
            output_samples(siz, &decode_set, &selected, planes, |component, plane| {
                component_samples_to_bytes(component.bits_per_sample, component.signed, plane)
            })?
        }
        WaveletTransform::Irreversible97 => {
            let mut planes = reconstruct_irreversible(
                &payload,
                siz,
                coding_style,
                geometry,
                &parsed.contributions,
            )?;
            if transformed {
                let [y, cb, cr, ..] = planes.as_mut_slice() else {
                    return Err(CodestreamError::SizeOverflow);
                };
                transform::inverse_irreversible_color_transform(y, cb, cr).map_err(|_| {
                    invalid(
                        None,
                        Some(Marker::Cod),
                        "inverse irreversible component transform produced a non-finite sample",
                    )
                })?;
            }
            output_samples(siz, &decode_set, &selected, planes, |component, plane| {
                irreversible_component_samples_to_bytes(component, &plane)
            })?
        }
    };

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
            samples[slot].clone()
        } else {
            samples[slot].take()
        }
        .ok_or(CodestreamError::SizeOverflow)?;
        decoded.push(DecodedComponent { samples: plane });
    }

    let first = siz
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

/// Tile-component geometry for the sorted decode set.
#[derive(Clone, Copy)]
struct ComponentGeometry<'a> {
    decode_set: &'a [u16],
    topologies: &'a [Part1PrecinctTopology],
}

impl ComponentGeometry<'_> {
    fn allocate<T: Copy>(&self, zero: T) -> Result<Vec<Vec<T>>> {
        self.topologies
            .iter()
            .map(|topology| {
                let len = usize::try_from(
                    topology
                        .tile_component
                        .width()
                        .checked_mul(topology.tile_component.height())
                        .ok_or(CodestreamError::SizeOverflow)?,
                )
                .map_err(|_| CodestreamError::SizeOverflow)?;
                let mut plane = Vec::new();
                plane
                    .try_reserve_exact(len)
                    .map_err(|_| CodestreamError::SizeOverflow)?;
                plane.resize(len, zero);
                Ok(plane)
            })
            .collect()
    }

    fn slot(&self, contribution: &PacketCodeBlockContribution) -> Option<(usize, usize)> {
        let slot = self
            .decode_set
            .binary_search(&contribution.component_index)
            .ok()?;
        Some((slot, self.slot_stride(slot)?))
    }

    fn slot_stride(&self, slot: usize) -> Option<usize> {
        usize::try_from(self.topologies.get(slot)?.tile_component.width()).ok()
    }

    /// Each decomposed resolution as (width, height, odd x0, odd y0), lowest
    /// first, in tile-component coordinates.
    fn levels(&self, slot: usize) -> Result<Vec<(usize, usize, bool, bool)>> {
        let topology = self
            .topologies
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        topology
            .resolutions
            .iter()
            .skip(1)
            .map(|resolution| {
                let bounds = resolution.bounds;
                Ok((
                    usize::try_from(bounds.width()).map_err(|_| CodestreamError::SizeOverflow)?,
                    usize::try_from(bounds.height()).map_err(|_| CodestreamError::SizeOverflow)?,
                    bounds.x0 % 2 == 1,
                    bounds.y0 % 2 == 1,
                ))
            })
            .collect()
    }
}

/// Decode one classic code-block into `coefficients`, which is resized to
/// the code-block area.
fn decode_code_block(
    payload: &dyn PacketByteSource,
    coding_style: CodingStyleMarker,
    contribution: &PacketCodeBlockContribution,
    irreversible: bool,
    workspace: &mut Part1ComponentDecodeWorkspace,
) -> Result<()> {
    let segment =
        code_block_segment_from_source(payload, contribution, &mut workspace.segment_scratch)?;
    let decode_spec = code_block_decode_spec(coding_style, contribution)?;
    let implicit_coding_segment = [tier1::CodeBlockSegment {
        byte_len: segment.len(),
        coding_passes: contribution.coding_passes,
    }];
    let coding_segments = if contribution.coding_segments.is_empty() {
        implicit_coding_segment.as_slice()
    } else {
        contribution.coding_segments.as_slice()
    };
    let coefficients = &mut workspace.coefficient_scratch;
    coefficients.clear();
    coefficients.resize(decode_spec.dimensions.coefficient_count(), 0);
    if irreversible {
        tier1::decode_irreversible_code_block_segments_with_adaptive_scratch_outcome(
            segment,
            coding_segments,
            decode_spec,
            coefficients,
            &mut workspace.tier1_scratch,
        )
    } else {
        decode_tier1_code_block_fast(
            segment,
            coding_segments,
            decode_spec,
            coefficients,
            &mut workspace.tier1_scratch,
        )
    }
    .map_err(map_tier1_error)?;
    Ok(())
}

fn reconstruct_reversible(
    payload: &dyn PacketByteSource,
    coding_style: CodingStyleMarker,
    geometry: ComponentGeometry<'_>,
    contributions: &[PacketCodeBlockContribution],
) -> Result<Vec<Vec<i32>>> {
    let mut planes = geometry.allocate(0_i32)?;
    let mut workspace = Part1ComponentDecodeWorkspace::new();
    for contribution in contributions {
        let Some((slot, stride)) = geometry.slot(contribution) else {
            continue;
        };
        decode_code_block(payload, coding_style, contribution, false, &mut workspace)?;
        place_code_block_coefficients(
            &mut planes[slot],
            stride,
            contribution,
            &workspace.coefficient_scratch,
        )?;
    }

    let mut scratch = Vec::new();
    for (slot, plane) in planes.iter_mut().enumerate() {
        let stride = geometry
            .slot_stride(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        for (width, height, odd_x, odd_y) in geometry.levels(slot)? {
            if width == 0 || height == 0 {
                continue;
            }
            // F.3.6: a length-one signal at an odd coordinate is a lone
            // high-pass sample, reconstructed as half its coefficient. The
            // horizontal pass runs first, so its halving precedes the call.
            if width == 1 && odd_x {
                for row in 0..height {
                    plane[row * stride] >>= 1;
                }
            }
            let config = transform::Reversible53Config {
                width,
                height,
                stride,
                edges: transform::Reversible53Edges::from_tile_origin(
                    usize::from(odd_x),
                    usize::from(odd_y),
                    width,
                    height,
                ),
                sample_range: transform::ComponentSampleRange::signed(32),
            };
            scratch.clear();
            scratch.resize(config.scratch_len(), 0);
            transform::inverse_reversible_5_3(plane, config, &mut scratch).map_err(|_| {
                invalid(
                    None,
                    Some(Marker::Cod),
                    "inverse reversible 5-3 synthesis overflowed",
                )
            })?;
            if height == 1 && odd_y {
                for sample in &mut plane[..width] {
                    *sample >>= 1;
                }
            }
        }
    }
    Ok(planes)
}

fn reconstruct_irreversible(
    payload: &dyn PacketByteSource,
    siz: &SizMarker,
    coding_style: CodingStyleMarker,
    geometry: ComponentGeometry<'_>,
    contributions: &[PacketCodeBlockContribution],
) -> Result<Vec<Vec<f32>>> {
    let mut planes = geometry.allocate(0.0_f32)?;
    let mut workspace = Part1ComponentDecodeWorkspace::new();
    for contribution in contributions {
        let Some((slot, stride)) = geometry.slot(contribution) else {
            continue;
        };
        let component = siz
            .components
            .get(usize::from(contribution.component_index))
            .ok_or(CodestreamError::SizeOverflow)?;
        let step = contribution.irreversible_quantization_step.ok_or_else(|| {
            invalid(
                None,
                Some(Marker::Qcd),
                "the irreversible transform requires a scalar quantisation step for every sub-band",
            )
        })?;
        let gain = match contribution.subband {
            PacketSubbandKind::LowLow => 0,
            PacketSubbandKind::HighLow | PacketSubbandKind::LowHigh => 1,
            PacketSubbandKind::HighHigh => 2,
        };
        let delta = step
            .delta(component.bits_per_sample, gain)
            .map_err(|_| invalid(None, Some(Marker::Qcd), "quantisation step is out of range"))?;
        decode_code_block(payload, coding_style, contribution, true, &mut workspace)?;
        // The irreversible Tier-1 decoder returns coefficients in half-step
        // units with the E.1.1.2 reconstruction offset r = 1/2 applied.
        place_irreversible_code_block_coefficients(
            &mut planes[slot],
            stride,
            contribution,
            &workspace.coefficient_scratch,
            0.5 * delta,
        )?;
    }

    let mut scratch = Vec::new();
    for (slot, plane) in planes.iter_mut().enumerate() {
        let stride = geometry
            .slot_stride(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        for (width, height, odd_x, odd_y) in geometry.levels(slot)? {
            if width == 0 || height == 0 {
                continue;
            }
            // F.3.6, as for the reversible transform.
            if width == 1 && odd_x {
                for row in 0..height {
                    plane[row * stride] *= 0.5;
                }
            }
            let config = transform::Irreversible97Config {
                width,
                height,
                stride,
                edges: transform::Irreversible97Edges::from_tile_origin(
                    usize::from(odd_x),
                    usize::from(odd_y),
                    width,
                    height,
                ),
            };
            scratch.clear();
            scratch.resize(config.scratch_len(), 0.0);
            transform::inverse_irreversible_9_7(plane, config, &mut scratch).map_err(|_| {
                invalid(
                    None,
                    Some(Marker::Cod),
                    "inverse irreversible 9-7 synthesis produced a non-finite sample",
                )
            })?;
            if height == 1 && odd_y {
                for sample in &mut plane[..width] {
                    *sample *= 0.5;
                }
            }
        }
    }
    Ok(planes)
}

/// Convert the selected decode-set planes to packed samples. Planes decoded
/// only as component-transform inputs stay `None`.
fn output_samples<T>(
    siz: &SizMarker,
    decode_set: &[u16],
    selected: &[u16],
    planes: Vec<Vec<T>>,
    convert: impl Fn(&ComponentParameters, Vec<T>) -> Result<Vec<u8>>,
) -> Result<Vec<Option<Vec<u8>>>> {
    if planes.len() != decode_set.len() {
        return Err(CodestreamError::SizeOverflow);
    }
    decode_set
        .iter()
        .zip(planes)
        .map(|(index, plane)| {
            if !selected.contains(index) {
                return Ok(None);
            }
            let component = siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            convert(component, plane).map(Some)
        })
        .collect()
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
        SyntheticComponent, SyntheticPoc, SyntheticQuantisation, SyntheticSpec, encode,
        synthetic_component,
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
                let (width, height) = spec.component_dimensions(index);
                synthetic_component(*bits, *signed, width, height, index as u32 + 1)
            })
            .collect()
    }

    fn unpacked(bits: u8, signed: bool, bytes: &[u8]) -> Vec<i32> {
        if bits <= 8 {
            bytes
                .iter()
                .map(|byte| {
                    if signed {
                        i32::from(*byte as i8)
                    } else {
                        i32::from(*byte)
                    }
                })
                .collect()
        } else {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let value = u16::from_le_bytes(*pair);
                    if signed {
                        i32::from(value as i16)
                    } else {
                        i32::from(value)
                    }
                })
                .collect()
        }
    }

    /// Compare one decoded plane with its original: exactly for the lossless
    /// 5-3 path, and within one for the finely quantised 9-7 path.
    fn assert_matches(
        spec: &SyntheticSpec,
        decoded: &DecodedComponent,
        original: &SyntheticComponent,
        context: &str,
    ) {
        if !spec.irreversible {
            assert!(decoded.samples == packed(original), "{context}: {spec:?}");
            return;
        }
        let values = unpacked(original.bits_per_sample, original.signed, &decoded.samples);
        assert_eq!(values.len(), original.samples.len(), "{context}: {spec:?}");
        let worst = values
            .iter()
            .zip(&original.samples)
            .map(|(value, expected)| (value - expected).abs())
            .max()
            .unwrap_or(0);
        assert!(worst <= 1, "{context}: peak error {worst} for {spec:?}");
    }

    fn assert_round_trip(spec: &SyntheticSpec, formats: &[(u8, bool)]) -> Vec<u8> {
        let originals = components(spec, formats);
        let bytes = encode(spec, &originals);
        let decoded = decode_general_part1(&bytes, None, None)
            .unwrap_or_else(|error| panic!("{spec:?}: {error}"));
        assert_eq!((decoded.width, decoded.height), (spec.width, spec.height));
        assert_eq!(decoded.components.len(), originals.len());
        for (index, (decoded, original)) in decoded.components.iter().zip(&originals).enumerate() {
            assert_matches(
                spec,
                decoded,
                original,
                &alloc::format!("component {index}"),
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
        spec.component_transform = true;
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
        spec.component_transform = true;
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

        // Scalar quantisation with the reversible transform is refused by
        // the packet walker with a typed error.
        let mut lossy = base();
        lossy.irreversible = true;
        let mut reversible = encode(&lossy, &components(&lossy, &[(8, false)]));
        let cod = first_marker(&reversible, 0xff52);
        reversible[cod + 13] = 1;
        assert!(matches!(
            decode_general_part1(&reversible, None, None),
            Err(CodestreamError::Unsupported { .. })
        ));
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

    fn lossy(mut spec: SyntheticSpec) -> SyntheticSpec {
        spec.irreversible = true;
        spec
    }

    #[test]
    fn odd_image_and_tile_origins_round_trip_for_both_transforms() {
        let origins = [
            ((1, 1), (0, 0)),
            ((3, 5), (2, 4)),
            ((7, 2), (7, 2)),
            ((13, 11), (5, 0)),
        ];
        for irreversible in [false, true] {
            for (image_origin, tile_origin) in origins {
                for (index, progression) in ORDERS.into_iter().enumerate() {
                    let mut spec = base();
                    spec.irreversible = irreversible;
                    spec.image_origin = image_origin;
                    spec.tile_origin = tile_origin;
                    spec.progression = progression;
                    if index % 2 == 0 {
                        explicit_precincts(&mut spec);
                    }
                    assert_round_trip(&spec, &[(8, false), (10, true)]);
                }
            }
        }
    }

    #[test]
    fn length_one_signals_at_odd_coordinates_round_trip() {
        // Each case reaches a one-sample row or column at an odd coordinate
        // at one or more decomposition levels.
        let cases = [
            ((1, 1), (1, 1), 2),
            ((3, 1), (2, 9), 3),
            ((5, 3), (9, 1), 3),
            ((1, 0), (1, 7), 2),
            ((0, 1), (6, 1), 3),
            ((7, 5), (3, 2), 4),
            ((9, 9), (23, 17), 5),
        ];
        for irreversible in [false, true] {
            for (image_origin, (width, height), levels) in cases {
                let mut spec = SyntheticSpec::new(width, height);
                spec.irreversible = irreversible;
                spec.image_origin = image_origin;
                spec.decomposition_levels = levels;
                spec.layers = 2;
                assert_round_trip(&spec, &[(8, false)]);
                spec.progression = ProgressionOrder::Rpcl;
                assert_round_trip(&spec, &[(12, true)]);
            }
        }
    }

    #[test]
    fn subsampled_components_round_trip_in_every_progression_order() {
        for irreversible in [false, true] {
            for progression in ORDERS {
                let mut spec = base();
                spec.irreversible = irreversible;
                spec.image_origin = (5, 3);
                spec.tile_origin = (1, 2);
                spec.progression = progression;
                explicit_precincts(&mut spec);
                // RPCL and PCRL require power-of-two separations (B.12.1.3
                // and B.12.1.4); the other orders take any separation.
                spec.sampling = match progression {
                    ProgressionOrder::Rpcl | ProgressionOrder::Pcrl => {
                        vec![(1, 1), (2, 2), (4, 1), (1, 2)]
                    }
                    _ => vec![(1, 1), (2, 3), (3, 1), (5, 7)],
                };
                assert_round_trip(&spec, &[(8, false), (8, false), (9, true), (12, false)]);
            }
        }
    }

    #[test]
    fn irreversible_quantisation_styles_and_component_transform_round_trip() {
        for quantisation in [
            SyntheticQuantisation::Derived,
            SyntheticQuantisation::Expounded,
        ] {
            let mut spec = lossy(base());
            spec.quantisation = quantisation;
            assert_round_trip(&spec, &[(8, false)]);
            assert_round_trip(&spec, &[(16, true)]);
            spec.component_transform = true;
            assert_round_trip(&spec, &[(8, false); 3]);
            assert_round_trip(&spec, &[(12, false), (12, false), (12, false), (5, true)]);
            spec.component_qcc = true;
            spec.redundant_coc = true;
            assert_round_trip(&spec, &[(10, true), (10, true), (10, true), (1, false)]);
            spec.image_origin = (3, 1);
            spec.sampling = vec![(2, 1), (2, 1), (2, 1), (1, 3)];
            spec.layers = 5;
            spec.code_block_style = BYPASS | TERMALL;
            assert_round_trip(&spec, &[(16, false), (16, false), (16, false), (7, false)]);
        }
    }

    #[test]
    fn reversible_component_transform_round_trips_with_subsampling_and_origin() {
        let mut spec = base();
        spec.component_transform = true;
        spec.image_origin = (1, 3);
        spec.tile_origin = (0, 3);
        spec.sampling = vec![(2, 2), (2, 2), (2, 2), (3, 1)];
        spec.progression = ProgressionOrder::Cprl;
        explicit_precincts(&mut spec);
        assert_round_trip(&spec, &[(8, false), (8, false), (8, false), (11, true)]);
    }

    #[test]
    fn component_selection_follows_requested_order_through_ict_with_subsampling() {
        let mut spec = lossy(base());
        spec.component_transform = true;
        spec.image_origin = (2, 7);
        spec.sampling = vec![(1, 2), (1, 2), (1, 2), (2, 1)];
        let originals = components(&spec, &[(8, false), (8, false), (8, false), (9, false)]);
        let bytes = encode(&spec, &originals);
        let decoded = decode_general_part1(&bytes, Some(&[3, 1, 3]), None).unwrap();
        for (decoded, index) in decoded.components.iter().zip([3, 1, 3]) {
            assert_matches(&spec, decoded, &originals[index], "selected component");
        }
        let alone = decode_general_part1(&bytes, Some(&[2]), None).unwrap();
        assert_matches(&spec, &alone.components[0], &originals[2], "component 2");
        let untransformed = decode_general_part1(&bytes, Some(&[3]), None).unwrap();
        assert_matches(
            &spec,
            &untransformed.components[0],
            &originals[3],
            "component 3",
        );
    }

    #[test]
    fn component_transform_requires_matching_components_zero_to_two() {
        let mut spec = base();
        spec.sampling = vec![(1, 1), (1, 1), (2, 1)];
        let bytes = encode(&spec, &components(&spec, &[(8, false); 3]));
        let cod = first_marker(&bytes, 0xff52);
        let mut transformed = bytes.clone();
        transformed[cod + 8] = 1;
        let codestream = parse(&transformed).unwrap();
        assert!(!is_general_part1_profile(&codestream));
        assert!(matches!(
            decode_general_part1(&transformed, None, None),
            Err(CodestreamError::InvalidMarker { .. })
        ));

        let spec = base();
        let bytes = encode(
            &spec,
            &components(&spec, &[(8, false), (8, false), (9, false)]),
        );
        let mut transformed = bytes.clone();
        transformed[first_marker(&bytes, 0xff52) + 8] = 1;
        assert!(matches!(
            decode_general_part1(&transformed, None, None),
            Err(CodestreamError::InvalidMarker { .. })
        ));
    }

    #[test]
    fn components_without_samples_are_refused() {
        // A one-column image at x = 1 leaves no samples in a component with
        // horizontal separation 3 (B-12).
        let mut spec = SyntheticSpec::new(1, 4);
        spec.image_origin = (1, 0);
        spec.sampling = vec![(1, 1), (3, 1)];
        spec.decomposition_levels = 1;
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        assert_refused(&bytes, UnsupportedConstruct::PacketDecode);
    }
}
