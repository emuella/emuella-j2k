//! General standard-derived Part 1 decode path.
//!
//! This path runs after every profile-scoped route and admits codestreams by
//! the constructs they use rather than by a fixed profile. The design, its
//! limits and its staging are documented in `docs/general-part1-decode.md`.
//!
//! Behaviour follows ISO/IEC 15444-1:2024 (retrieval revision
//! `34e5d1639b9f121807e620c001893ca9d2c8f977`): Annex A, A.4.2 and A.6.1–A.6.6
//! (PDF pages 39–56) for tile-parts and for the main- and tile-header marker
//! segments and their precedence, A.7.4 and A.7.5 (pages 59–60) for packed
//! packet headers, and A.8 (pages 60–61) for SOP and EPH; Annex B, B.2–B.12
//! (pages 79–100) for the reference grid, tiles, tile-components, precincts,
//! code-blocks, packet headers and progression, including POC volumes; Annex E,
//! E.1 (pages 129–130) for scalar dequantisation; Annex F, F.3 (pages 132–143)
//! for the inverse wavelet transforms at any tile-component origin; and
//! Annex G (pages 153–155) for the inverse DC level shift and the inverse
//! reversible and irreversible component transforms.
//!
//! The current admission envelope is any tile grid at any image and tile
//! origin, tile-parts in any interleaving, packet headers in the bit stream or
//! packed in PPM or PPT, any component sampling, classic Tier-1 coding, the
//! reversible 5-3 or irreversible 9-7 transform, one effective coding style
//! across the components of each tile, no multiple component transform or the
//! transform that matches the wavelet, and 1- to 16-bit signed or unsigned
//! components. Tile-header COD, COC, QCD, QCC and POC are resolved by their
//! A.6 precedence, so coding styles may differ between tiles.

use super::*;

/// Upper bound on the decoded samples retained across all selected components.
///
/// Each image-component plane is separately bounded by the native Part 1
/// limit of 64 Mi samples. This aggregate bound keeps the 32-bit
/// reconstruction working set at or below 1 GiB.
pub const MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES: u64 =
    4 * MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES;

const PART2_CAPABILITIES_BIT: u16 = 0x8000;
const MAX_GENERAL_PART1_PRECISION: u8 = 16;

/// One admitted tile and the coding style shared by its components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GeneralPart1Tile {
    rect: TileRect,
    coding_style: CodingStyleMarker,
}

/// True when the marker summary lies inside the general Part 1 admission
/// envelope, judged without the codestream bytes.
///
/// Tile-header COD, COC, QCD, QCC and POC segments, and the agreement of
/// each quantisation style with its transform, need the marker contents, so
/// this header-only check refuses codestreams with tile-header coding
/// markers. Use [`is_general_part1_codestream`] for the complete admission.
/// Admission does not decode packets; damaged packet data still fails during
/// decode with a typed error.
pub fn is_general_part1_profile(codestream: &Codestream) -> bool {
    admit(None, codestream).is_ok()
}

/// Explain why a marker summary is outside the header-only general Part 1
/// envelope of [`is_general_part1_profile`].
///
/// Returns `Ok(())` when it is admitted.
pub fn admit_general_part1(codestream: &Codestream) -> Result<()> {
    admit(None, codestream).map(|_| ())
}

/// True when `codestream`, parsed from `input`, lies inside the general
/// Part 1 admission envelope.
///
/// This is the complete admission used by [`decode_general_part1`]: it
/// resolves tile-header COD, COC, QCD, QCC and POC segments by their A.6
/// precedence and checks every effective quantisation against its transform.
/// Admission does not decode packets; damaged packet data still fails during
/// decode with a typed error.
pub fn is_general_part1_codestream(input: &[u8], codestream: &Codestream) -> bool {
    admit(Some(input), codestream).is_ok()
}

/// Explain why `codestream`, parsed from `input`, is outside the general
/// Part 1 envelope of [`is_general_part1_codestream`].
///
/// Returns `Ok(())` when it is admitted.
pub fn admit_general_part1_codestream(input: &[u8], codestream: &Codestream) -> Result<()> {
    admit(Some(input), codestream).map(|_| ())
}

/// Decode an admitted codestream to native component samples.
///
/// `components` selects component indices in output order; `None` selects
/// every component. `max_layers` bounds the quality layers consumed. Samples
/// use the same packing as the profile-scoped routes: one byte for up to
/// 8 bits and two little-endian bytes for 9 to 16 bits per component. Each
/// component plane holds that image-component's samples in raster order,
/// assembled from every tile, so a subsampled component is smaller than the
/// image, whose reference-grid width and height the result reports.
pub fn decode_general_part1(
    input: &[u8],
    components: Option<&[u16]>,
    max_layers: Option<u16>,
) -> Result<DecodedImage> {
    let codestream = parse(input)?;
    let tiles = admit(Some(input), &codestream)?;
    decode_admitted(input, &codestream, &tiles, components, max_layers)
}

/// Admit a codestream tile by tile. With `input`, tile-header markers are
/// resolved; without it, they are refused.
fn admit(input: Option<&[u8]>, codestream: &Codestream) -> Result<Vec<GeneralPart1Tile>> {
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
        let plane_samples = image_component_samples(siz, component);
        if plane_samples == 0 || plane_samples > MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::PacketDecode,
                "the general Part 1 path decodes 1 to 64 Mi samples per component",
            ));
        }
    }
    reject_unadmitted_markers(codestream, input.is_some())?;

    let rects = tile_rects(codestream)?;
    validate_tile_parts(codestream, &rects)?;
    let state = input
        .map(|input| {
            resolve_effective_header_state(input, siz, codestream.kind, &codestream.markers)
        })
        .transpose()?;
    let main_style = match state {
        Some(_) => None,
        None => Some(uniform_effective_coding_style(codestream)?),
    };

    let mut tiles = Vec::new();
    tiles
        .try_reserve_exact(rects.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for rect in rects {
        let (coding_style, styles) = match (&state, main_style) {
            (Some(state), _) => {
                let styles = tile_component_styles(state, siz.component_count(), rect.tile_index)?;
                let first = *styles.first().ok_or(CodestreamError::SizeOverflow)?;
                if styles.iter().any(|style| *style != first) {
                    return Err(general_unsupported(
                        Some(Marker::Coc),
                        UnsupportedConstruct::PacketDecode,
                        "the general Part 1 path does not yet admit coding styles that differ between the components of a tile",
                    ));
                }
                (first, styles)
            }
            (None, Some(style)) => (style, Vec::new()),
            (None, None) => return Err(CodestreamError::SizeOverflow),
        };
        validate_tile_coding_style(siz, coding_style)?;
        if let Some(state) = &state {
            tile_component_quantization(state, rect.tile_index, &styles)?;
        }
        // A tile-component may hold no samples (B-12); it then has no
        // precincts and no packets (B-16, B.6). The topology still validates
        // its geometry here so that admission and decode agree.
        for index in 0..siz.component_count() {
            Part1PrecinctTopology::new(siz, rect, index, coding_style)?;
        }
        tiles.push(GeneralPart1Tile { rect, coding_style });
    }
    Ok(tiles)
}

/// Width and height of one image-component (B-12 over the whole image area).
fn image_component_dimensions(siz: &SizMarker, component: &ComponentParameters) -> (u64, u64) {
    let span = |origin: u32, end: u32, separation: u8| {
        let separation = u64::from(separation.max(1));
        u64::from(end)
            .div_ceil(separation)
            .saturating_sub(u64::from(origin).div_ceil(separation))
    };
    (
        span(
            siz.image_origin_x,
            siz.reference_grid_width,
            component.horizontal_separation,
        ),
        span(
            siz.image_origin_y,
            siz.reference_grid_height,
            component.vertical_separation,
        ),
    )
}

/// Samples in one image-component.
fn image_component_samples(siz: &SizMarker, component: &ComponentParameters) -> u64 {
    let (width, height) = image_component_dimensions(siz, component);
    width * height
}

/// Check one tile's effective coding style.
fn validate_tile_coding_style(siz: &SizMarker, coding_style: CodingStyleMarker) -> Result<()> {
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
    Ok(())
}

/// Check the tile-parts against the tile grid (A.4.2): every tile has at
/// least one tile-part, each tile's parts appear in TPsot order from zero, and
/// a non-zero TNsot gives their number.
fn validate_tile_parts(codestream: &Codestream, rects: &[TileRect]) -> Result<()> {
    for tile_part in &codestream.tiles {
        if rects
            .binary_search_by_key(&tile_part.tile_index, |rect| rect.tile_index)
            .is_err()
        {
            return Err(invalid(
                None,
                Some(Marker::Sot),
                "SOT tile index is outside the tile grid",
            ));
        }
        if tile_part.payload_offset.is_none() || tile_part.payload_len.is_none() {
            return Err(general_unsupported(
                Some(Marker::Sod),
                UnsupportedConstruct::MarkerSegment,
                "the general Part 1 path requires every tile-part payload",
            ));
        }
    }
    let groups = RetainedTilePartGroups::new(&codestream.tiles);
    for rect in rects {
        let mut count = 0_usize;
        for (position, tile_part) in groups
            .tile_parts(&codestream.tiles, rect.tile_index)
            .enumerate()
        {
            if usize::from(tile_part.tile_part_index) != position {
                return Err(invalid(
                    None,
                    Some(Marker::Sot),
                    "the tile-parts of a tile must appear in TPsot order from zero",
                ));
            }
            count = position + 1;
        }
        if count == 0 {
            return Err(general_unsupported(
                Some(Marker::Sot),
                UnsupportedConstruct::MarkerSegment,
                "the general Part 1 path requires at least one tile-part for every tile",
            ));
        }
        if groups
            .tile_parts(&codestream.tiles, rect.tile_index)
            .filter_map(|tile_part| tile_part.tile_part_count)
            .any(|declared| declared != 0 && usize::from(declared) != count)
        {
            return Err(invalid(
                None,
                Some(Marker::Sot),
                "TNsot must be zero or the number of tile-parts of its tile",
            ));
        }
    }
    Ok(())
}

/// Effective coding style of every component in one tile (A.6.1, A.6.2):
/// tile COC, then tile COD, then main COC, then main COD.
pub(crate) fn tile_component_styles(
    state: &EffectiveHeaderState,
    component_count: u16,
    tile_index: u16,
) -> Result<Vec<CodingStyleMarker>> {
    let mut styles = Vec::new();
    styles
        .try_reserve_exact(usize::from(component_count))
        .map_err(|_| CodestreamError::SizeOverflow)?;
    styles.extend((0..component_count).map(|component| state.coding_style(tile_index, component)));
    Ok(styles)
}

/// Effective quantisation of every component in one tile (A.6.4, A.6.5):
/// tile QCC, then tile QCD, then main QCC, then main QCD. Each declaration
/// must suit its component's transform and provide every sub-band of the
/// tile-component, and every sub-band must have a decodable magnitude
/// bitplane. A scalar-derived declaration is already expanded by equation
/// E-5 relative to its LL step, so it is truncated like the others.
pub(crate) fn tile_component_quantization(
    state: &EffectiveHeaderState,
    tile_index: u16,
    styles: &[CodingStyleMarker],
) -> Result<Vec<ComponentQuantization>> {
    let mut quantization = Vec::new();
    quantization
        .try_reserve_exact(styles.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for (component, style) in styles.iter().enumerate() {
        let declaration = state.quantization(
            tile_index,
            u16::try_from(component).map_err(|_| CodestreamError::SizeOverflow)?,
        );
        validate_quantization_transform_compatibility(
            declaration.quantization.style,
            style.transform,
            declaration.marker,
            declaration.marker_offset,
        )?;
        let expected = coding_style_subband_count(*style)?;
        if declaration.quantization.steps.len() < expected {
            return Err(invalid(
                Some(declaration.marker_offset),
                Some(declaration.marker),
                "quantisation does not provide every sub-band of its tile-component",
            ));
        }
        let mut resolved = declaration.quantization.clone();
        resolved.steps.truncate(expected);
        for subband in 0..expected {
            resolved.available_bitplanes(subband, style.entropy_coder)?;
        }
        quantization.push(resolved);
    }
    Ok(quantization)
}

/// Admit marker segments by where they occur. Tile-header coding,
/// quantisation and progression overrides are admitted only when their
/// contents can be read; region-of-interest scaling is staged for a later
/// increment and is refused here.
fn reject_unadmitted_markers(codestream: &Codestream, tile_headers_readable: bool) -> Result<()> {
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
            | Marker::Ppm
            | Marker::Ppt
            | Marker::Com
            | Marker::Crg
            | Marker::Sop
            | Marker::Eph => None,
            Marker::Cod | Marker::Coc | Marker::Qcd | Marker::Qcc | Marker::Poc
                if main_header || tile_headers_readable =>
            {
                None
            }
            Marker::Cod | Marker::Coc | Marker::Qcd | Marker::Qcc | Marker::Poc => Some((
                UnsupportedConstruct::MarkerSegment,
                "tile-header coding, quantisation and progression markers need the codestream bytes for general Part 1 admission",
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

/// Sorted component indices `selected` needs decoded in one tile: the
/// selection plus components 0 to 2 when the tile's component transform
/// takes any of them as input.
fn decode_set(selected: &[u16], component_transform: bool) -> Vec<u16> {
    let mut decode_set = selected.to_vec();
    if component_transform && selected.iter().any(|index| *index < 3) {
        decode_set.extend_from_slice(&[0, 1, 2]);
    }
    decode_set.sort_unstable();
    decode_set.dedup();
    decode_set
}

fn decode_admitted(
    input: &[u8],
    codestream: &Codestream,
    tiles: &[GeneralPart1Tile],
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

    let any_component_transform = tiles
        .iter()
        .any(|tile| tile.coding_style.multiple_component_transform);
    let mut aggregate = 0_u64;
    for index in decode_set(&selected, any_component_transform) {
        let component = siz
            .components
            .get(usize::from(index))
            .ok_or(CodestreamError::SizeOverflow)?;
        aggregate = aggregate
            .checked_add(image_component_samples(siz, component))
            .ok_or(CodestreamError::SizeOverflow)?;
    }
    if aggregate > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path is bounded to 256 Mi decoded samples per request",
        ));
    }

    // One packed image-component plane per distinct selected component.
    let outputs = decode_set(&selected, false);
    let mut planes = Vec::new();
    planes
        .try_reserve_exact(outputs.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for index in &outputs {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        let len = usize::try_from(image_component_samples(siz, component))
            .ok()
            .and_then(|samples| samples.checked_mul(sample_bytes(component)))
            .ok_or(CodestreamError::SizeOverflow)?;
        let mut plane = Vec::new();
        plane
            .try_reserve_exact(len)
            .map_err(|_| CodestreamError::SizeOverflow)?;
        plane.resize(len, 0_u8);
        planes.push(plane);
    }

    let scope = CodestreamPacketScope::new(input, codestream, None);
    for tile in tiles {
        let tile_samples = decode_tile(&scope, *tile, &selected, max_layers)?;
        for (index, plane) in outputs.iter().zip(&mut planes) {
            let component = siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let samples = tile_samples
                .iter()
                .find(|(decoded, _)| decoded == index)
                .map(|(_, samples)| samples)
                .ok_or(CodestreamError::SizeOverflow)?;
            let Some(placement) = tile_component_placement(codestream, tile.rect, component)?
            else {
                if !samples.is_empty() {
                    return Err(CodestreamError::SizeOverflow);
                }
                continue;
            };
            let (stride, _) = image_component_dimensions(siz, component);
            stitch_tile_sample_plane(
                plane,
                usize::try_from(stride).map_err(|_| CodestreamError::SizeOverflow)?,
                sample_bytes(component),
                placement,
                samples,
            )?;
        }
    }

    let mut planes: Vec<Option<Vec<u8>>> = planes.into_iter().map(Some).collect();
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(selected.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for (position, index) in selected.iter().enumerate() {
        let slot = outputs
            .binary_search(index)
            .map_err(|_| CodestreamError::SizeOverflow)?;
        let repeated = selected[position + 1..].contains(index);
        let plane = if repeated {
            planes[slot].clone()
        } else {
            planes[slot].take()
        }
        .ok_or(CodestreamError::SizeOverflow)?;
        decoded.push(DecodedComponent { samples: plane });
    }

    let first = siz
        .components
        .get(usize::from(selected[0]))
        .ok_or(CodestreamError::SizeOverflow)?;
    Ok(DecodedImage {
        width: codestream.image_width(),
        height: codestream.image_height(),
        bits_per_sample: first.bits_per_sample,
        signed: first.signed,
        components: decoded,
    })
}

/// Where a tile-component lands in its image-component plane, or `None` when
/// it holds no samples. Equation B-12 leaves a tile-component of a non-empty
/// image-component empty when the tile spans no multiple of the component's
/// separation in some direction; it then has no precincts at any resolution
/// (B-16), so it has no packets (B.6) and contributes nothing to the plane.
fn tile_component_placement(
    codestream: &Codestream,
    tile: TileRect,
    component: &ComponentParameters,
) -> Result<Option<TileRect>> {
    let siz = &codestream.siz;
    let spans_samples = |origin: u32, offset: u32, length: u32, separation: u8| {
        let start = origin
            .checked_add(offset)
            .ok_or(CodestreamError::SizeOverflow)?;
        let end = start
            .checked_add(length)
            .ok_or(CodestreamError::SizeOverflow)?;
        let separation = u32::from(separation);
        if separation == 0 {
            return Err(CodestreamError::SizeOverflow);
        }
        Ok(end.div_ceil(separation) > start.div_ceil(separation))
    };
    let wide = spans_samples(
        siz.image_origin_x,
        tile.x,
        tile.width,
        component.horizontal_separation,
    )?;
    let high = spans_samples(
        siz.image_origin_y,
        tile.y,
        tile.height,
        component.vertical_separation,
    )?;
    if !wide || !high {
        return Ok(None);
    }
    component_tile_rect(codestream, tile, component).map(Some)
}

/// Packed bytes per sample in the output planes.
fn sample_bytes(component: &ComponentParameters) -> usize {
    usize::from(component.bits_per_sample.div_ceil(8))
}

/// Decode one tile and return the packed tile-component samples of each
/// distinct selected component.
fn decode_tile(
    scope: &CodestreamPacketScope<'_>,
    tile: GeneralPart1Tile,
    selected: &[u16],
    max_layers: Option<u16>,
) -> Result<Vec<(u16, Vec<u8>)>> {
    let siz = &scope.codestream.siz;
    let coding_style = tile.coding_style;
    let component_transform = coding_style.multiple_component_transform;
    let decode_set = decode_set(selected, component_transform);
    let mut topologies = Vec::new();
    topologies
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::SizeOverflow)?;
    for index in &decode_set {
        topologies.push(Part1PrecinctTopology::new(
            siz,
            tile.rect,
            *index,
            coding_style,
        )?);
    }

    let payload = scope.tile_payload_spans(tile.rect)?;
    let parsed = parse_default_precinct_packets_in_scope(
        scope,
        tile.rect,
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
    let samples = match coding_style.transform {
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
            output_samples(siz, &decode_set, selected, planes, |component, plane| {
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
            output_samples(siz, &decode_set, selected, planes, |component, plane| {
                irreversible_component_samples_to_bytes(component, &plane)
            })?
        }
    };
    Ok(decode_set
        .into_iter()
        .zip(samples)
        .filter_map(|(index, samples)| samples.map(|samples| (index, samples)))
        .collect())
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
        SyntheticComponent, SyntheticPacketHeaders, SyntheticPoc, SyntheticQuantisation,
        SyntheticSpec, SyntheticTileOverride, SyntheticTilePartOrder, encode, synthetic_component,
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
        let lossy = spec.irreversible
            || spec
                .tile_overrides
                .iter()
                .any(|entry| (entry.cod || entry.coc) && entry.coding.irreversible);
        if !lossy {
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
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        assert!(is_general_part1_profile(&parse(&bytes).unwrap()));

        let rgn = [0xff, 0x5e, 0x00, 0x05, 0x00, 0x00, 0x02];
        assert_refused(
            &insert_main_header(&bytes, &rgn),
            UnsupportedConstruct::MarkerSegment,
        );

        // A tile COC for component 0 alone gives the tile's components
        // different code-block styles (A.6.2); heterogeneous styles are a
        // later increment.
        let coc = [
            0xff, 0x53, 0x00, 0x09, 0x00, 0x00, 0x03, 0x01, 0x00, VCAUSAL, 0x01,
        ];
        let heterogeneous = insert_tile_header(&bytes, &coc);
        let codestream = parse(&heterogeneous).unwrap();
        assert!(!is_general_part1_codestream(&heterogeneous, &codestream));
        match decode_general_part1(&heterogeneous, None, None) {
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::PacketDecode,
                marker: Some(Marker::Coc),
                ..
            }) => {}
            other => panic!("expected a heterogeneous-style refusal, got {other:?}"),
        }

        // Scalar quantisation with the reversible transform is refused by
        // the complete admission and by decode with a typed error.
        let mut lossy = base();
        lossy.irreversible = true;
        let mut reversible = encode(&lossy, &components(&lossy, &[(8, false)]));
        let cod = first_marker(&reversible, 0xff52);
        reversible[cod + 13] = 1;
        let codestream = parse(&reversible).unwrap();
        assert!(matches!(
            admit_general_part1_codestream(&reversible, &codestream),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::PacketDecode,
                marker: Some(Marker::Qcd),
                ..
            })
        ));
        assert!(matches!(
            decode_general_part1(&reversible, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::PacketDecode,
                ..
            })
        ));
    }

    /// Per tile, how many tile-components hold no samples (B-12).
    fn empty_tile_components(bytes: &[u8]) -> Vec<usize> {
        let codestream = parse(bytes).unwrap();
        tile_rects(&codestream)
            .unwrap()
            .into_iter()
            .map(|rect| {
                codestream
                    .siz
                    .components
                    .iter()
                    .filter(|component| {
                        tile_component_placement(&codestream, rect, component)
                            .unwrap()
                            .is_none()
                    })
                    .count()
            })
            .collect()
    }

    #[test]
    fn edge_tile_components_without_samples_round_trip() {
        // The last tile row covers one reference-grid row at an odd
        // coordinate, so a component with vertical separation 2 has no
        // samples there, although its image-component has (B-12, B-16).
        for irreversible in [false, true] {
            for (index, order) in ORDERS.into_iter().enumerate() {
                let mut spec = tiled(base(), (9, 13));
                spec.irreversible = irreversible;
                spec.image_origin = (13, 11);
                spec.tile_origin = (5, 0);
                spec.sampling = vec![(1, 1), (1, 2)];
                spec.progression = order;
                spec.sop = index % 2 == 0;
                spec.eph = index % 3 == 0;
                if index % 2 == 1 {
                    explicit_precincts(&mut spec);
                }
                let bytes = assert_round_trip(&spec, &[(8, false), (8, false)]);
                let empty = empty_tile_components(&bytes);
                assert_eq!(empty.iter().filter(|count| **count == 1).count(), 5);
                assert!(empty.iter().all(|count| *count <= 1));
            }
        }
    }

    #[test]
    fn interior_tile_components_without_samples_round_trip() {
        // One-column tiles leave a component with horizontal separation 2
        // empty in every tile at an odd x, and one-row tiles leave a
        // component with vertical separation 4 empty in three rows of
        // every four, throughout the grid rather than only at its edge.
        for irreversible in [false, true] {
            for (tile_size, sampling) in [
                ((1, 5), vec![(1, 1), (2, 1), (2, 2)]),
                ((7, 1), vec![(4, 4), (1, 1), (1, 4)]),
            ] {
                for (index, order) in ORDERS.into_iter().enumerate() {
                    let mut spec = tiled(SyntheticSpec::new(11, 9), tile_size);
                    spec.irreversible = irreversible;
                    spec.image_origin = (2, 1);
                    spec.tile_origin = (2, 1);
                    spec.decomposition_levels = 2;
                    spec.layers = 2;
                    spec.sampling = sampling.clone();
                    spec.progression = order;
                    if index % 2 == 1 {
                        spec.precincts = Some(vec![(1, 1), (2, 1), (2, 2)]);
                    }
                    let bytes = assert_round_trip(&spec, &[(8, false), (10, true), (7, false)]);
                    let empty = empty_tile_components(&bytes);
                    assert!(empty.contains(&2), "{empty:?}");
                    assert!(empty.contains(&0), "{empty:?}");
                }
            }
        }
    }

    #[test]
    fn poc_volumes_confined_to_empty_tile_components_round_trip() {
        // The first volume names only component 1, which has no samples in
        // the one-column tiles at odd x, so it schedules no packet there
        // (B.6, B-16); the second volume then schedules the rest.
        for irreversible in [false, true] {
            let mut spec = tiled(SyntheticSpec::new(8, 6), (1, 6));
            spec.irreversible = irreversible;
            spec.image_origin = (2, 0);
            spec.tile_origin = (2, 0);
            spec.decomposition_levels = 2;
            spec.layers = 2;
            spec.sampling = vec![(1, 1), (2, 1)];
            spec.pocs = vec![
                SyntheticPoc {
                    resolution_start: 0,
                    component_start: 1,
                    layer_end: 2,
                    resolution_end: 3,
                    component_end: 2,
                    progression: ProgressionOrder::Lrcp,
                },
                SyntheticPoc {
                    resolution_start: 0,
                    component_start: 0,
                    layer_end: 2,
                    resolution_end: 3,
                    component_end: 2,
                    progression: ProgressionOrder::Rpcl,
                },
            ];
            let bytes = assert_round_trip(&spec, &[(8, false), (8, true)]);
            let empty = empty_tile_components(&bytes);
            assert!(empty.contains(&1), "{empty:?}");
        }
    }

    #[test]
    fn tiles_whose_components_all_lack_samples_round_trip() {
        // Every component has horizontal separation 2, so one-column tiles
        // at odd x hold no samples in any component and carry no packets at
        // all, across tile-parts and packed packet headers.
        for headers in [
            SyntheticPacketHeaders::InBitStream,
            SyntheticPacketHeaders::Ppm,
            SyntheticPacketHeaders::Ppt,
        ] {
            for (parts, order, unspecified) in [
                (1, SyntheticTilePartOrder::TileMajor, false),
                (2, SyntheticTilePartOrder::Interleaved, true),
            ] {
                let mut spec = tiled(SyntheticSpec::new(9, 6), (1, 4));
                spec.image_origin = (1, 1);
                spec.tile_origin = (1, 0);
                spec.decomposition_levels = 1;
                spec.layers = 2;
                spec.sampling = vec![(2, 1), (2, 2)];
                spec.packet_headers = headers;
                spec.tile_parts = parts;
                spec.tile_part_order = order;
                spec.unspecified_tile_part_counts = unspecified;
                spec.sop = true;
                spec.eph = true;
                let bytes = assert_round_trip(&spec, &[(8, false), (9, true)]);
                let empty = empty_tile_components(&bytes);
                assert!(empty.contains(&2), "{empty:?}");
                assert_eq!(
                    sot_offsets(&bytes).len(),
                    spec.tile_grid_count() * usize::from(parts)
                );
            }
        }
    }

    #[test]
    fn component_transform_skips_tiles_where_its_components_lack_samples() {
        // Components 0 to 2 share separation 2, so they are empty together
        // in one-column tiles at odd x, where only component 3 has samples
        // and the component transform has nothing to invert (G.2, G.3).
        for irreversible in [false, true] {
            let mut spec = tiled(SyntheticSpec::new(10, 7), (1, 7));
            spec.irreversible = irreversible;
            spec.component_transform = true;
            spec.image_origin = (3, 2);
            spec.tile_origin = (3, 0);
            spec.decomposition_levels = 1;
            spec.sampling = vec![(2, 1), (2, 1), (2, 1), (1, 1)];
            let formats = [(8, false), (8, false), (8, false), (6, true)];
            let bytes = assert_round_trip(&spec, &formats);
            let empty = empty_tile_components(&bytes);
            assert!(empty.contains(&3), "{empty:?}");

            let originals = components(&spec, &formats);
            for selection in [&[3_u16, 1][..], &[2], &[3]] {
                let decoded = decode_general_part1(&bytes, Some(selection), None).unwrap();
                for (decoded, index) in decoded.components.iter().zip(selection) {
                    assert_matches(
                        &spec,
                        decoded,
                        &originals[usize::from(*index)],
                        &alloc::format!("component {index}"),
                    );
                }
            }
        }
    }

    #[test]
    fn irreversible_transform_without_scalar_quantisation_is_refused_at_admission() {
        // Sqcd style 0 with the 9-7 transform: the follow-up from the second
        // increment, so that inspection and decode agree.
        let spec = base();
        let mut bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let cod = first_marker(&bytes, 0xff52);
        bytes[cod + 13] = 0;
        let codestream = parse(&bytes).unwrap();
        // The header-only check does not read quantisation; the complete
        // one refuses.
        assert!(is_general_part1_profile(&codestream));
        assert!(!is_general_part1_codestream(&bytes, &codestream));
        assert!(matches!(
            admit_general_part1_codestream(&bytes, &codestream),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::PacketDecode,
                marker: Some(Marker::Qcd),
                ..
            })
        ));
        assert!(matches!(
            decode_general_part1(&bytes, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::PacketDecode,
                ..
            })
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

    fn tiled(mut spec: SyntheticSpec, tile_size: (u32, u32)) -> SyntheticSpec {
        spec.tile_size = Some(tile_size);
        spec
    }

    fn sot_offsets(bytes: &[u8]) -> Vec<usize> {
        parse(bytes)
            .unwrap()
            .markers
            .iter()
            .filter(|segment| segment.marker.code() == 0xff90)
            .map(|segment| segment.offset)
            .collect()
    }

    #[test]
    fn tile_grids_round_trip_at_odd_origins_for_both_transforms() {
        // (image origin, tile origin, tile size, sampling): grids whose edge
        // tiles are partial on every side, including single-sample tiles.
        let cases: [((u32, u32), (u32, u32), (u32, u32), Vec<(u8, u8)>); 5] = [
            ((0, 0), (0, 0), (16, 16), vec![]),
            ((5, 3), (2, 1), (11, 7), vec![(1, 1), (2, 1)]),
            ((13, 11), (5, 0), (9, 14), vec![(1, 1), (1, 2)]),
            ((7, 2), (7, 2), (32, 5), vec![(2, 2), (2, 2)]),
            ((3, 3), (0, 0), (4, 4), vec![]),
        ];
        for irreversible in [false, true] {
            for (index, (image_origin, tile_origin, tile_size, sampling)) in
                cases.iter().enumerate()
            {
                let mut spec = tiled(base(), *tile_size);
                spec.irreversible = irreversible;
                spec.image_origin = *image_origin;
                spec.tile_origin = *tile_origin;
                spec.sampling = sampling.clone();
                spec.progression = ORDERS[index % ORDERS.len()];
                if index % 2 == 1 {
                    explicit_precincts(&mut spec);
                }
                assert_round_trip(&spec, &[(8, false), (11, true)]);
            }
        }
        // One-sample tiles at an odd origin.
        let mut spec = SyntheticSpec::new(5, 3);
        spec.image_origin = (1, 1);
        spec.tile_origin = (1, 1);
        spec.tile_size = Some((1, 1));
        spec.decomposition_levels = 1;
        assert_round_trip(&spec, &[(8, false)]);
    }

    #[test]
    fn component_transform_applies_per_tile_across_a_grid() {
        for irreversible in [false, true] {
            let mut spec = tiled(base(), (12, 10));
            spec.irreversible = irreversible;
            spec.component_transform = true;
            spec.image_origin = (3, 1);
            spec.tile_origin = (1, 0);
            assert_round_trip(&spec, &[(8, false), (8, false), (8, false), (6, true)]);

            let originals = components(&spec, &[(9, true), (9, true), (9, true)]);
            let bytes = encode(&spec, &originals);
            let decoded = decode_general_part1(&bytes, Some(&[2, 0]), None).unwrap();
            assert_eq!((decoded.width, decoded.height), (spec.width, spec.height));
            assert_matches(&spec, &decoded.components[0], &originals[2], "component 2");
            assert_matches(&spec, &decoded.components[1], &originals[0], "component 0");
        }
    }

    #[test]
    fn tile_parts_round_trip_in_tile_major_and_interleaved_order() {
        for order in [
            SyntheticTilePartOrder::TileMajor,
            SyntheticTilePartOrder::Interleaved,
        ] {
            for parts in [1, 2, 5] {
                for unspecified in [false, true] {
                    let mut spec = tiled(base(), (16, 16));
                    spec.image_origin = (3, 2);
                    spec.tile_parts = parts;
                    spec.tile_part_order = order;
                    spec.unspecified_tile_part_counts = unspecified;
                    spec.sop = true;
                    spec.eph = true;
                    let bytes = assert_round_trip(&spec, &[(8, false), (8, false)]);
                    let tiles = spec.tile_grid_count();
                    assert_eq!(sot_offsets(&bytes).len(), tiles * usize::from(parts));
                }
            }
        }
    }

    #[test]
    fn packed_packet_headers_round_trip_in_ppm_and_ppt() {
        for headers in [SyntheticPacketHeaders::Ppm, SyntheticPacketHeaders::Ppt] {
            for (parts, order) in [
                (1, SyntheticTilePartOrder::TileMajor),
                (3, SyntheticTilePartOrder::Interleaved),
            ] {
                for (sop, eph) in [(false, false), (true, true), (true, false)] {
                    for limit in [65_532, 48] {
                        let mut spec = tiled(base(), (20, 16));
                        spec.image_origin = (1, 2);
                        spec.packet_headers = headers;
                        spec.packed_segment_limit = limit;
                        spec.tile_parts = parts;
                        spec.tile_part_order = order;
                        spec.sop = sop;
                        spec.eph = eph;
                        explicit_precincts(&mut spec);
                        let bytes = assert_round_trip(&spec, &[(8, false), (12, true)]);
                        let marker = match headers {
                            SyntheticPacketHeaders::Ppm => Marker::Ppm,
                            _ => Marker::Ppt,
                        };
                        let segments = parse(&bytes)
                            .unwrap()
                            .markers
                            .iter()
                            .filter(|segment| segment.marker == marker)
                            .count();
                        assert!(segments >= 1);
                        if limit < 1_000 {
                            // More segments than tile-parts, so Zppm runs past
                            // one per tile-part and some tile-part header
                            // holds several PPT segments.
                            assert!(segments > spec.tile_grid_count() * usize::from(parts));
                        }
                    }
                }
            }
        }
        let mut spec = lossy(tiled(base(), (16, 8)));
        spec.component_transform = true;
        let inline = encode(&spec, &components(&spec, &[(8, false); 3]));
        spec.packet_headers = SyntheticPacketHeaders::Ppt;
        let packed = encode(&spec, &components(&spec, &[(8, false); 3]));
        assert_eq!(
            decode_general_part1(&inline, None, None).unwrap(),
            decode_general_part1(&packed, None, None).unwrap()
        );
    }

    fn override_coding(levels: u8) -> SyntheticSpec {
        let mut coding = base();
        coding.decomposition_levels = levels;
        coding
    }

    #[test]
    fn tile_coding_style_overrides_round_trip() {
        let mut spec = tiled(base(), (20, 16));
        spec.image_origin = (1, 0);

        // Tile 0: a tile COD changes every coding parameter.
        let mut coding = override_coding(1);
        coding.progression = ProgressionOrder::Rpcl;
        coding.layers = 5;
        coding.code_block_exponents = (2, 4);
        coding.code_block_style = BYPASS | TERMALL;
        coding.precincts = Some(vec![(2, 2), (3, 3)]);
        coding.sop = true;
        coding.eph = true;
        let mut cod = SyntheticTileOverride::new(0, coding);
        cod.cod = true;
        cod.qcd = true;

        // Tile 1: a tile COD with tile COCs that repeat its style (A.6.1, A.6.2).
        let mut coding = override_coding(4);
        coding.code_block_exponents = (4, 3);
        coding.code_block_style = SEGSYM | VCAUSAL;
        coding.progression = ProgressionOrder::Cprl;
        coding.layers = 2;
        let mut both = SyntheticTileOverride::new(1, coding);
        both.cod = true;
        both.coc = true;
        both.qcd = true;

        // Tile 2: tile COCs alone switch to the irreversible transform; the
        // tile QCD supplies matching scalar quantisation.
        let mut coding = override_coding(2);
        coding.irreversible = true;
        coding.quantisation = SyntheticQuantisation::Derived;
        let mut transform = SyntheticTileOverride::new(2, coding);
        transform.coc = true;
        transform.qcd = true;

        spec.tile_overrides = vec![cod, both, transform];
        assert_round_trip(&spec, &[(8, false), (10, false)]);

        // A tile COD with the component transform in one tile only.
        let mut spec = tiled(base(), (16, 16));
        let mut coding = override_coding(3);
        coding.component_transform = true;
        coding.irreversible = true;
        let mut mct = SyntheticTileOverride::new(3, coding);
        mct.cod = true;
        mct.qcd = true;
        spec.tile_overrides = vec![mct];
        assert_round_trip(&spec, &[(8, false); 3]);
    }

    #[test]
    fn tile_quantisation_takes_precedence_over_main_qcc() {
        let mut spec = lossy(tiled(base(), (19, 15)));
        spec.component_qcc = true;
        spec.guard_bits = 1;
        let mut overrides = Vec::new();
        for (tile, qcd, qcc) in [(0, true, false), (1, false, true), (2, true, true)] {
            let mut coding = lossy(base());
            coding.guard_bits = 3 + tile as u8;
            coding.quantisation = if tile == 1 {
                SyntheticQuantisation::Derived
            } else {
                SyntheticQuantisation::Expounded
            };
            let mut entry = SyntheticTileOverride::new(tile, coding);
            entry.qcd = qcd;
            entry.qcc = qcc;
            overrides.push(entry);
        }
        spec.tile_overrides = overrides;
        assert_round_trip(&spec, &[(8, false), (12, true)]);

        // The reversible path: tile QCD exponents for a tile whose COD adds
        // decomposition levels.
        let mut spec = tiled(base(), (19, 15));
        let mut entry = SyntheticTileOverride::new(1, override_coding(5));
        entry.cod = true;
        entry.qcd = true;
        entry.coding.guard_bits = 4;
        spec.tile_overrides = vec![entry];
        assert_round_trip(&spec, &[(8, false), (12, true)]);
    }

    fn volume(
        layer_end: u16,
        resolution_end: u8,
        component_end: u16,
        progression: ProgressionOrder,
    ) -> SyntheticPoc {
        SyntheticPoc {
            resolution_start: 0,
            component_start: 0,
            layer_end,
            resolution_end,
            component_end,
            progression,
        }
    }

    #[test]
    fn tile_poc_segments_span_tile_parts() {
        for order in [
            SyntheticTilePartOrder::TileMajor,
            SyntheticTilePartOrder::Interleaved,
        ] {
            for headers in [
                SyntheticPacketHeaders::InBitStream,
                SyntheticPacketHeaders::Ppt,
            ] {
                let mut spec = tiled(base(), (20, 16));
                spec.tile_part_order = order;
                spec.packet_headers = headers;
                spec.sop = true;
                explicit_precincts(&mut spec);
                // The main POC applies to tiles without their own.
                spec.pocs = vec![
                    volume(2, 4, 2, ProgressionOrder::Cprl),
                    volume(3, 4, 2, ProgressionOrder::Lrcp),
                ];
                let mut first = SyntheticTileOverride::new(0, base());
                first.poc_segments = vec![
                    vec![volume(1, 2, 2, ProgressionOrder::Rpcl)],
                    vec![
                        volume(1, 4, 2, ProgressionOrder::Pcrl),
                        volume(2, 4, 1, ProgressionOrder::Lrcp),
                    ],
                    vec![volume(3, 4, 2, ProgressionOrder::Rlcp)],
                ];
                let mut second = SyntheticTileOverride::new(3, base());
                second.poc_segments = vec![vec![volume(3, 4, 2, ProgressionOrder::Cprl)]];
                spec.tile_overrides = vec![first, second];
                spec.tile_parts = 2;
                let bytes = assert_round_trip(&spec, &[(8, false), (8, false)]);
                assert_eq!(sot_offsets(&bytes).len(), 3 + 1 + 2 + 2);
            }
        }
    }

    #[test]
    fn baseline_encoder_tile_grids_decode_through_the_general_path() {
        let samples = vec![17_u8; 64 * 48];
        let bytes = encode_grayscale_u8_two_decomp_multitile(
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
        let codestream = parse(&bytes).unwrap();
        assert!(is_general_part1_profile(&codestream));
        let decoded = decode_general_part1(&bytes, None, None).unwrap();
        assert_eq!((decoded.width, decoded.height), (64, 48));
        assert_eq!(decoded.components[0].samples, samples);
    }

    #[test]
    fn tile_header_markers_need_the_complete_admission() {
        let mut spec = tiled(base(), (16, 16));
        let mut entry = SyntheticTileOverride::new(1, override_coding(2));
        entry.cod = true;
        spec.tile_overrides = vec![entry];
        let bytes = assert_round_trip(&spec, &[(8, false)]);
        let codestream = parse(&bytes).unwrap();
        assert!(!is_general_part1_profile(&codestream));
        assert!(is_general_part1_codestream(&bytes, &codestream));
        assert!(admit_general_part1_codestream(&bytes, &codestream).is_ok());
    }

    #[test]
    fn damaged_tile_part_sequences_fail_closed() {
        let mut spec = tiled(base(), (16, 16));
        spec.tile_parts = 2;
        spec.sop = true;
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        let sots = sot_offsets(&bytes);
        assert!(decode_general_part1(&bytes, None, None).is_ok());

        // Tile-parts of one tile out of TPsot order (A.4.2).
        let mut swapped = bytes.clone();
        swapped[sots[0] + 10] = 1;
        swapped[sots[1] + 10] = 0;
        assert!(decode_general_part1(&swapped, None, None).is_err());

        // A TNsot that is neither zero nor the count.
        let mut miscounted = bytes.clone();
        miscounted[sots[0] + 11] = 3;
        miscounted[sots[1] + 11] = 3;
        assert!(decode_general_part1(&miscounted, None, None).is_err());

        // A repeated TPsot.
        let mut repeated = bytes.clone();
        repeated[sots[1] + 10] = 0;
        assert!(decode_general_part1(&repeated, None, None).is_err());

        // A tile index outside the grid.
        let mut outside = bytes.clone();
        outside[sots[0] + 4..sots[0] + 6].copy_from_slice(&99_u16.to_be_bytes());
        assert!(decode_general_part1(&outside, None, None).is_err());

        // A tile with no tile-parts.
        let missing = [&bytes[..sots[0]], &bytes[sots[2]..]].concat();
        match decode_general_part1(&missing, None, None) {
            Err(CodestreamError::Unsupported { .. } | CodestreamError::InvalidMarker { .. }) => {}
            other => panic!("expected a refusal, got {other:?}"),
        }

        // Truncation inside later tile-parts, with and without packed headers.
        for headers in [
            SyntheticPacketHeaders::InBitStream,
            SyntheticPacketHeaders::Ppm,
            SyntheticPacketHeaders::Ppt,
        ] {
            let mut spec = spec.clone();
            spec.packet_headers = headers;
            spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
            let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
            let sots = sot_offsets(&bytes);
            for cut in [sots[1] + 20, sots[sots.len() / 2] + 15, bytes.len() - 5] {
                let mut truncated = bytes[..cut].to_vec();
                truncated.extend_from_slice(&[0xff, 0xd9]);
                assert!(
                    decode_general_part1(&truncated, None, None).is_err(),
                    "{headers:?} cut at {cut}"
                );
            }
            // Damage around the last tile-part's SOD: whatever the outcome,
            // decoding returns rather than panicking.
            let last = *sots.last().unwrap();
            let mut damaged = bytes.clone();
            let sod = last
                + bytes[last..]
                    .windows(2)
                    .position(|pair| pair == [0xff, 0x93])
                    .unwrap();
            damaged[sod - 1] ^= 0x5a;
            damaged[sod + 2] ^= 0xff;
            damaged[sod + 3] ^= 0xff;
            let _ = decode_general_part1(&damaged, None, None);
        }
    }
}
