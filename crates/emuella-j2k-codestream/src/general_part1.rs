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
//! Region-of-interest scaling follows A.6.3 (pages 51–52) and Annex H, H.1
//! (page 156).
//!
//! The current admission envelope is any tile grid at any image and tile
//! origin, tile-parts in any interleaving, packet headers in the bit stream or
//! packed in PPM or PPT, any component sampling, classic Tier-1 coding, the
//! reversible 5-3 or irreversible 9-7 transform chosen per tile-component, no
//! multiple component transform or the transform that matches the wavelet of
//! components 0 to 2, or, from a source, the array-based transforms of ISO/IEC
//! 15444-2 Annex J, Maxshift RGN, and 1- to 32-bit signed or unsigned
//! components (A.5.1, page 47, allows up to 38 bits). Every sub-band's
//! magnitude bit-planes (E-2), with any Maxshift added, must fit the classic
//! Tier-1 coefficient store of 30 planes. Main- and tile-header COD, COC, QCD, QCC, RGN and POC are
//! resolved by their A.6 precedence, so coding styles may differ between
//! tiles and between the components of one tile. RPCL and PCRL volumes need
//! power-of-two separations in the components they cover (B.12.1.3 and
//! B.12.1.4, page 97).

use super::*;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

mod component_stages;
mod kernel_synthesis;
mod masking_stage;
mod offset_stage;
mod one_direction;
mod point_stage;
mod reuse;
mod threads;
#[cfg(feature = "std")]
mod tile_queue;

use crate::part2::component_transform::{
    self, CodedPlanes, ComponentTransforms, MAX_COMPONENT_TRANSFORM_OPERATIONS, Selections,
    TransformPlan,
};
use crate::part2::dc_offset::DcOffsets;
use crate::part2::decomposition::{Decomposition, Split, TileDecompositions};
use crate::part2::kernel::{Kernel, Kernels, Real};
use crate::part2::point_transform::PointTransforms;
use crate::part2::precinct_quantiser::PrecinctQuantisers;
use crate::part2::quantiser::{Quantiser, Quantisers};
use crate::part2::visual_masking::VisualMasks;
use crate::part2::{
    Part2Signalling, Part2VisualMasking, declares_only_part2, is_decoded_segment,
    is_decomposition_segment, is_kernel_segment, is_precinct_quantisation_segment, precinct_length,
    trellis,
};

pub(crate) use reuse::SourceReuse;
pub use reuse::{GENERAL_PART1_RETAINED_PLAN_BYTES, GENERAL_PART1_RETAINED_WORKSPACE_BYTES};
use reuse::{PlanKey, Pooled, Scratch, TilePlan};
use threads::{Level, Shared, Threads};
#[cfg(feature = "std")]
use tile_queue::TileQueue;

#[cfg(test)]
std::thread_local! {
    /// Tiles and code-blocks decoded on this thread, so tests can check
    /// what a region request reads.
    static DECODED_TILES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static DECODED_TILE_INDICES: core::cell::RefCell<Vec<u16>> =
        const { core::cell::RefCell::new(Vec::new()) };
    /// Tiles whose packet state this thread counted.
    #[cfg(feature = "std")]
    static COUNTED_TILES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Packets whose headers a decode on this thread parsed.
    pub(crate) static PARSED_PACKETS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
    static DECODED_CODE_BLOCKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    static DECODED_HT_CODE_BLOCKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Whether decodes on this thread pack a packable slot's code-blocks as
    /// they are placed, so a test can compare that with packing the plane.
    static PACK_AS_PLACED: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
    /// Slots whose code-blocks a decode on this thread packed as it placed
    /// them.
    static PACKED_AS_PLACED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// HT sets whose cleanup pass the native cleanup kernel decoded.
    static NATIVE_HT_CLEANUPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Tile-components synthesised only over the window their output needs.
    static WINDOWED_SYNTHESES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Window plans whose required sub-band regions were checked to hold
    /// every band interval the code-block selection keeps.
    static SUPPORT_CHECKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Classic code-blocks whose included coding passes carried no bytes.
    static EMPTY_SEGMENT_CODE_BLOCKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Reconstruct realigned region-of-interest coefficients with r = 0 in
    /// place of r = 1/2, so a test can show what that choice alone changes.
    static ROI_RECONSTRUCTION_AT_ZERO: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// The HT and the classic code-blocks that this thread decoded since the last
/// call.
#[cfg(test)]
pub(crate) fn decoded_code_blocks() -> (usize, usize) {
    let ht = DECODED_HT_CODE_BLOCKS.take();
    (ht, DECODED_CODE_BLOCKS.take() - ht)
}

/// Largest tile count times component count the general Part 1 path admits.
/// Admission resolves each tile-component's coding style and precinct
/// topology, including tile-components that hold no samples, so this bounds
/// that work independently of the decoded-sample bounds. Where Part 2
/// component transforms make more image components than the codestream has,
/// those count instead, because a decode visits each of them in every tile.
pub const MAX_GENERAL_PART1_TILE_COMPONENTS: u64 = 1 << 22;

/// Upper bound on the samples one request decodes, summed over the
/// components it reconstructs: those of the request's window at its
/// resolution, whatever the size of the image.
///
/// It also bounds, for the tiles decoded at once, the samples of the whole
/// 32-bit coefficient planes they hold, which so stay at or below 1 GiB. A
/// windowed synthesis beside such a plane adds at most half of it, or
/// 512 Ki samples where that is more, and releases them before the next. A
/// tile whose whole planes would exceed this bound holds, for one component
/// after another, only the coefficients its window needs and a windowed
/// synthesis of those. When any component the request
/// reconstructs is above 16 bits, every one of them counts twice: a tile
/// with a wide irreversible component reconstructs all of its irreversible
/// components in 64-bit samples.
pub const MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES: u64 =
    4 * MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES;

/// Upper bound on the samples that one tile-component of a tile beyond
/// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`] holds to synthesise its
/// window: the coefficients the window needs and the storage of their
/// windowed synthesis. Such a tile's components are decoded one after
/// another, each leaving only its output.
///
/// That storage follows the window, whatever the code-blocks it lies in. A
/// compact window needs about five times its samples. A window of few rows or
/// columns depends on many times its own, up to about a hundred: this bound
/// admits every reversible window that the retired prepared engine served,
/// and refuses only irreversible windows of one or a few rows or columns
/// that are tens of millions of samples long.
const MAX_GENERAL_PART1_WINDOW_SAMPLES: u64 = 1 << 33;

const MAX_GENERAL_PART1_PRECISION: u8 = 32;
/// Precision above which irreversible components reconstruct in `f64` and
/// output samples take three or four bytes.
const MAX_NARROW_PRECISION: u8 = 16;
/// Magnitude bit-planes the classic Tier-1 coefficient store holds.
const MAX_CLASSIC_MAGNITUDE_BITPLANES: u8 = 30;

/// One admitted tile. Its per-component coding styles and Maxshift values
/// are resolved again when it is decoded, so admission keeps no per-component
/// state for every tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GeneralPart1Tile {
    rect: TileRect,
    /// COD selects a multiple component transform of Part 1 for the tile.
    component_transform: bool,
    /// The plan of the Part 2 component transform that the tile applies.
    array_transform: Option<u32>,
}

/// Effective Maxshift region-of-interest scaling values (A.6.3, PDF pages
/// 51–52): a main-header RGN applies to its component in every tile, and a
/// tile-header RGN overrides it for its component in that tile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Maxshifts {
    main: HeaderMap<u16, u8>,
    tiles: HeaderMap<(u16, u16), u8>,
}

impl Maxshifts {
    /// Resolve every RGN segment. Each header may declare at most one RGN per
    /// component, a tile-header RGN belongs in the first tile-part header of
    /// its tile, and Part 1 defines only the implicit Maxshift style.
    pub(crate) fn resolve(input: &[u8], codestream: &Codestream) -> Result<Self> {
        let mut shifts = Self::default();
        let mut main_header = true;
        let mut tile_part: Option<TilePartState> = None;
        for segment in &codestream.markers {
            match segment.marker {
                Marker::Sot => {
                    main_header = false;
                    tile_part = Some(parse_sot(
                        checked_slice(input, segment.data_offset, segment.data_len)?,
                        segment.offset,
                    )?);
                }
                Marker::Sod | Marker::Eoc => tile_part = None,
                Marker::Rgn => {
                    let declaration = parse_rgn_declaration(input, segment, &codestream.siz)?;
                    if declaration.style != 0 {
                        return Err(unsupported(
                            Some(segment.offset),
                            Some(Marker::Rgn),
                            UnsupportedConstruct::MarkerSegment,
                            "Part 1 defines only the implicit Maxshift ROI style Srgn=0",
                        ));
                    }
                    let component = declaration.component_index;
                    let repeated = if main_header {
                        !shifts.main.insert_once(component, declaration.shift)?
                    } else {
                        let Some(tile_part) = tile_part.as_ref() else {
                            return Err(invalid(
                                Some(segment.offset),
                                Some(Marker::Rgn),
                                "RGN must occur in the main header or a tile-part header",
                            ));
                        };
                        if tile_part.tile_part_index != 0 {
                            return Err(invalid(
                                Some(segment.offset),
                                Some(Marker::Rgn),
                                "a tile-header RGN belongs in the first tile-part header of its tile",
                            ));
                        }
                        !shifts
                            .tiles
                            .insert_once((tile_part.tile_index, component), declaration.shift)?
                    };
                    if repeated {
                        return Err(invalid(
                            Some(segment.offset),
                            Some(Marker::Rgn),
                            "a header repeats an RGN declaration for one component",
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(shifts)
    }

    /// The Maxshift scaling value of one tile-component, if any.
    pub(crate) fn shift(&self, tile: u16, component: u16) -> Option<u8> {
        self.tiles
            .get(&(tile, component))
            .or_else(|| self.main.get(&component))
            .copied()
    }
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

/// Admitted tiles, with what Part 2 extensions do to their samples.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AdmittedTiles<'a> {
    pub(crate) tiles: &'a [GeneralPart1Tile],
    pub(crate) transforms: Option<&'a ComponentTransforms>,
    pub(crate) points: Option<&'a PointTransforms>,
    pub(crate) offsets: Option<&'a DcOffsets>,
    pub(crate) quantisers: Option<&'a Quantisers>,
    pub(crate) masks: Option<&'a VisualMasks>,
}

impl<'a> AdmittedTiles<'a> {
    /// SIZ with the components that a decode returns: the codestream's own,
    /// or those that CBD declares for Part 2 component transforms, with the
    /// depths that NLT gives them.
    fn image_siz<'b>(&self, codestream: &'b Codestream) -> &'b SizMarker
    where
        'a: 'b,
    {
        self.points
            .map(PointTransforms::image_siz)
            .or(self.transforms.map(ComponentTransforms::image_siz))
            .unwrap_or(&codestream.siz)
    }

    /// What the Part 2 component transforms of `tiles` do for the image
    /// components `selected`.
    fn select(&self, tiles: &[GeneralPart1Tile], selected: &[u16]) -> Result<Selections> {
        match self.transforms {
            Some(transforms) => transforms.select(
                selected,
                tiles.iter().filter_map(|tile| tile.array_transform),
            ),
            None => Ok(Selections::default()),
        }
    }
}

/// The codestream components that `tile` reconstructs for the image
/// components `selected`, for which `selections` holds what the Part 2
/// component transforms do.
fn tile_decode_set(
    tile: GeneralPart1Tile,
    selections: &Selections,
    selected: &[u16],
    before_component_transform: bool,
) -> Result<Vec<u16>> {
    match tile.array_transform {
        Some(plan) => Ok(selections.selection(plan)?.coded().to_vec()),
        None => Ok(decode_set(
            selected,
            tile.component_transform && !before_component_transform,
        )),
    }
}

/// The tiles of a codestream that passed the complete general Part 1
/// admission, ready for [`decode_general_part1_planned`].
///
/// It lets a caller that has already parsed the codestream admit and decode
/// it once rather than repeating the admission inside the decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralPart1Admission {
    tiles: Vec<GeneralPart1Tile>,
    /// The Part 2 component transforms, for a source that admits them.
    transforms: Option<Arc<ComponentTransforms>>,
    /// The Part 2 point transforms, for a source that admits them.
    points: Option<Arc<PointTransforms>>,
    /// The Part 2 DC offsets, for a source that admits them.
    offsets: Option<Arc<DcOffsets>>,
    /// The Part 2 quantisers, for a source that admits them.
    quantisers: Option<Arc<Quantisers>>,
    /// The Part 2 visual masking, for a source that admits it.
    masks: Option<Arc<VisualMasks>>,
    /// What the admission was resolved from, so that a decode can refuse an
    /// admission of another codestream.
    siz: SizMarker,
    input_len: usize,
    marker_segments: usize,
    /// [`header_digest`] of the marker segments the admission resolved.
    header_digest: u64,
}

/// Admit `codestream`, parsed from `input`, as [`admit_general_part1_codestream`]
/// does, and keep the admitted tiles for [`decode_general_part1_planned`].
pub fn plan_general_part1_codestream(
    input: &[u8],
    codestream: &Codestream,
) -> Result<GeneralPart1Admission> {
    plan_with_part2(input, codestream, None)
}

/// [`plan_general_part1_codestream`] for a codestream whose headers use the
/// extensions of `part2`.
pub(crate) fn plan_with_part2(
    input: &[u8],
    codestream: &Codestream,
    part2: Option<&Part2Signalling>,
) -> Result<GeneralPart1Admission> {
    let admitted = admit_with_part2(Some(input), codestream, part2)?;
    Ok(GeneralPart1Admission {
        tiles: admitted.tiles,
        transforms: admitted.transforms.map(Arc::new),
        points: admitted.points.map(Arc::new),
        offsets: admitted.offsets.map(Arc::new),
        quantisers: admitted.quantisers.map(Arc::new),
        masks: admitted.masks.map(Arc::new),
        siz: codestream.siz.try_copy()?,
        input_len: input.len(),
        marker_segments: codestream.markers.len(),
        header_digest: header_digest(input, codestream),
    })
}

/// A 64-bit FNV-1a digest of every marker segment of `codestream`, marker
/// code and parameters, as they appear in `input`: the main and tile-part
/// headers an admission is resolved from, without the packet data.
///
/// It guards against handing a decode the admission of another codestream
/// by mistake; it is not a defence against inputs crafted to collide.
fn header_digest(input: &[u8], codestream: &Codestream) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut digest = OFFSET_BASIS;
    for segment in &codestream.markers {
        let end = segment.data_offset.saturating_add(segment.data_len);
        let bytes = input.get(segment.offset..end).unwrap_or_default();
        let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        for byte in length.to_le_bytes().iter().chain(bytes) {
            digest = (digest ^ u64::from(*byte)).wrapping_mul(PRIME);
        }
    }
    digest
}

/// Decode a codestream admitted by [`plan_general_part1_codestream`] from
/// the same `input` and `codestream`. Selection and layers follow
/// [`decode_general_part1`].
///
/// An admission whose SIZ, input length, marker-segment count or digest of
/// the marker segments' bytes differs from `input` and `codestream` belongs
/// to another codestream and is refused as invalid input, as is one whose
/// tile disagrees with its effective COD about the component transform.
pub fn decode_general_part1_planned(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    components: Option<&[u16]>,
    max_layers: Option<u16>,
) -> Result<DecodedImage> {
    decode_general_part1_request(
        input,
        codestream,
        admission,
        GeneralPart1Request {
            components,
            max_layers,
            ..GeneralPart1Request::default()
        },
    )
}

/// A request to decode a codestream admitted by
/// [`plan_general_part1_codestream`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GeneralPart1Request<'a> {
    /// Component indices in output order; `None` selects every component.
    pub components: Option<&'a [u16]>,
    /// Quality layers consumed; `None` consumes every layer.
    pub max_layers: Option<u16>,
    /// Resolution levels discarded (ISO/IEC 15444-1:2024 B.5, equation
    /// B-14). Zero decodes full resolution. Every tile-component the request
    /// reconstructs must have at least this many decomposition levels, which
    /// [`general_part1_decomposition_levels`] reports.
    pub discard_levels: u8,
    /// Return each selected component as its codestream component, before
    /// any inverse component transform (G.1). Components 1 and 2 of a tile
    /// with a component transform are then refused; component 0 is returned
    /// in its own declared sample format, with the DC level shift applied.
    pub before_component_transform: bool,
    /// The reference-grid area to decode, absolute and inside the image
    /// area; `None` decodes the whole image area. Each image-component
    /// returns the samples of its grid at the requested resolution whose
    /// coordinates fall in the area's projection (B-2, B-14): each edge
    /// divided by the component's separation times `2^discard_levels`, with
    /// ceiling. The projection must hold at least one sample of every
    /// selected component and of the unit grid that sets the reported size.
    pub region: Option<ReferenceGridRect>,
}

/// Execution controls for a general Part 1 decode: a caller's stop flag and
/// a thread budget. The default never stops and decodes on the calling
/// thread.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct GeneralPart1Control<'a> {
    /// Read before each tile and each code-block the decode reconstructs.
    /// Once it reads `true` the decode stops and returns `Ok(None)`; nothing
    /// it had reconstructed is returned.
    pub stop: Option<&'a AtomicBool>,
    /// The most threads that decode at once, counting the calling thread.
    /// Zero and one decode on the calling thread; without the `std` feature
    /// every decode does. Threads take needed tiles first; threads left
    /// spare also decode a tile's code-blocks and synthesise its whole-plane
    /// decomposition levels. Tiles (B.3), code-blocks and synthesis lines are
    /// independent and each is computed exactly as on one thread, so the
    /// output does not depend on this value. A thread the operating system
    /// refuses lowers the parallelism rather than failing the decode.
    /// Only as many tiles decode at once as keep both the sum of their
    /// coefficient planes within
    /// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`] and the state of their
    /// packets within the 2 GiB that bound it for one tile, so threads raise
    /// neither bound. A decode of small tiles does hold more on more threads:
    /// the planes and packet state of each tile decoded at once. A thread
    /// sharing a tile's work adds only one code-block's scratch or two
    /// synthesis lines.
    pub threads: usize,
    /// Where the decode takes its coefficient planes and code-block and
    /// synthesis scratch from, and returns them to for the next decode: for
    /// a codestream in memory, which keeps nothing of its own, or a source
    /// opened for one request. A [`GeneralPart1Source`] decode given storage
    /// uses it in place of the source's own storage, and still uses and
    /// keeps the source's tile plans. Kept storage is cleared before each
    /// use, so the output does not depend on it.
    pub storage: Option<&'a GeneralPart1Storage>,
}

/// Decode storage a caller keeps between general Part 1 decodes, through
/// [`GeneralPart1Control::storage`]: coefficient planes and per-thread
/// code-block and synthesis scratch, at most
/// [`GENERAL_PART1_RETAINED_WORKSPACE_BYTES`] counted by capacity. It keeps
/// no plan, so it may serve decodes of different codestreams. Without the
/// `std` feature it keeps nothing.
pub struct GeneralPart1Storage(SourceReuse);

impl Default for GeneralPart1Storage {
    fn default() -> Self {
        Self(SourceReuse::storage_only())
    }
}

impl core::fmt::Debug for GeneralPart1Storage {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("GeneralPart1Storage")
            .field("retained_bytes", &self.retained_bytes())
            .finish()
    }
}

impl GeneralPart1Storage {
    /// Capacity-based bytes of the storage kept. Storage a running decode
    /// has taken is not counted.
    pub fn retained_bytes(&self) -> u64 {
        self.0.retained_bytes().1
    }

    /// Release all kept storage.
    pub fn release(&self) {
        self.0.release();
    }

    /// The largest code-block coefficient scratch kept, in coefficient
    /// slots, as [`Part1ComponentDecodeWorkspace::coefficient_capacity`]
    /// reports for each kept thread workspace.
    pub fn coefficient_capacity(&self) -> usize {
        self.0
            .kept_workspaces(Part1ComponentDecodeWorkspace::coefficient_capacity)
    }

    /// The largest fragmented code-block segment scratch kept, in bytes.
    pub fn segment_capacity(&self) -> usize {
        self.0
            .kept_workspaces(Part1ComponentDecodeWorkspace::segment_capacity)
    }

    /// The largest transform line scratch kept, in samples.
    pub fn transform_capacity(&self) -> usize {
        self.0
            .kept_workspaces(Part1ComponentDecodeWorkspace::transform_capacity)
    }

    /// The largest coefficient plane kept, in samples of any sample type,
    /// or the largest a kept thread workspace holds.
    pub fn full_coefficient_plane_capacity(&self) -> usize {
        self.0.largest_kept_plane().max(
            self.0
                .kept_workspaces(Part1ComponentDecodeWorkspace::full_coefficient_plane_capacity),
        )
    }

    /// The largest whole-synthesis scratch kept, in samples.
    pub fn full_transform_scratch_capacity(&self) -> usize {
        self.0
            .kept_workspaces(Part1ComponentDecodeWorkspace::full_transform_scratch_capacity)
    }

    /// The thread workspaces kept beyond the one the calling thread takes,
    /// that is, those a later decode's other threads take.
    pub fn parallel_worker_capacity(&self) -> usize {
        self.0.kept_workspace_count().saturating_sub(1)
    }
}

impl<'a> GeneralPart1Control<'a> {
    /// Returns this control with `stop` set.
    #[must_use]
    pub fn with_stop(mut self, stop: &'a AtomicBool) -> Self {
        self.stop = Some(stop);
        self
    }

    /// Returns this control with `threads` replaced.
    #[must_use]
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = threads;
        self
    }

    /// Returns this control with `storage` set.
    #[must_use]
    pub fn with_storage(mut self, storage: &'a GeneralPart1Storage) -> Self {
        self.storage = Some(storage);
        self
    }
}

/// The work of one general Part 1 decode, counted as
/// `emuella_j2k::Part1DecodeWork` counts the prepared Part 1 engine's.
///
/// Code-blocks count once each when Tier-1 decodes them, with their
/// coefficients. A tile-component synthesised over its output window adds
/// the window synthesis's own counts, and its horizontal and vertical values
/// as DWT samples. One synthesised whole adds, for each decomposition level
/// it synthesises, that level's samples as horizontal and as vertical values
/// and one lifting update per value and lifting step; it adds its retained
/// resolution's samples as coefficients loaded, output samples and DWT
/// samples. Tile-components that return no sample add nothing. The counts
/// do not depend on the thread budget.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralPart1Work {
    pub code_blocks_decoded: u64,
    pub tier1_coefficients: u64,
    pub dwt_samples: u64,
    pub synthesis_coefficients_loaded: u64,
    pub synthesis_horizontal_values: u64,
    pub synthesis_vertical_values: u64,
    pub synthesis_lifting_updates: u64,
    pub synthesis_output_samples: u64,
    pub windowed_synthesis_component_tiles: u64,
    pub full_synthesis_component_tiles: u64,
}

impl GeneralPart1Work {
    fn add(&mut self, other: &Self) {
        self.code_blocks_decoded = self
            .code_blocks_decoded
            .saturating_add(other.code_blocks_decoded);
        self.tier1_coefficients = self
            .tier1_coefficients
            .saturating_add(other.tier1_coefficients);
        self.dwt_samples = self.dwt_samples.saturating_add(other.dwt_samples);
        self.add_synthesis(&transform::WindowSynthesisWork {
            coefficients_loaded: other.synthesis_coefficients_loaded,
            horizontal_values: other.synthesis_horizontal_values,
            vertical_values: other.synthesis_vertical_values,
            lifting_updates: other.synthesis_lifting_updates,
            output_samples: other.synthesis_output_samples,
        });
        self.windowed_synthesis_component_tiles = self
            .windowed_synthesis_component_tiles
            .saturating_add(other.windowed_synthesis_component_tiles);
        self.full_synthesis_component_tiles = self
            .full_synthesis_component_tiles
            .saturating_add(other.full_synthesis_component_tiles);
    }

    fn add_synthesis(&mut self, work: &transform::WindowSynthesisWork) {
        self.synthesis_coefficients_loaded = self
            .synthesis_coefficients_loaded
            .saturating_add(work.coefficients_loaded);
        self.synthesis_horizontal_values = self
            .synthesis_horizontal_values
            .saturating_add(work.horizontal_values);
        self.synthesis_vertical_values = self
            .synthesis_vertical_values
            .saturating_add(work.vertical_values);
        self.synthesis_lifting_updates = self
            .synthesis_lifting_updates
            .saturating_add(work.lifting_updates);
        self.synthesis_output_samples = self
            .synthesis_output_samples
            .saturating_add(work.output_samples);
    }

    /// Count one code-block Tier-1 decoded.
    fn code_block(&mut self, contribution: &PacketCodeBlockContribution) {
        self.code_blocks_decoded = self.code_blocks_decoded.saturating_add(1);
        self.tier1_coefficients = self
            .tier1_coefficients
            .saturating_add(u64::from(contribution.width) * u64::from(contribution.height));
    }

    /// Count one tile-component synthesised over its output window.
    fn windowed(&mut self, report: &transform::WindowSynthesisReport) {
        self.add_synthesis(&report.work);
        self.dwt_samples = self
            .dwt_samples
            .saturating_add(report.work.horizontal_values)
            .saturating_add(report.work.vertical_values);
        self.windowed_synthesis_component_tiles =
            self.windowed_synthesis_component_tiles.saturating_add(1);
    }

    /// Count one tile-component synthesised whole: `levels` as
    /// [`ComponentGeometry::levels`] lists them, to a retained resolution
    /// of `retained` samples.
    fn whole(&mut self, levels: &[SynthesisLevel], retained: u64, transform: WaveletTransform) {
        let steps = match transform {
            WaveletTransform::Reversible53 => 2_u64,
            WaveletTransform::Irreversible97 => 4,
        };
        let mut work = transform::WindowSynthesisWork {
            coefficients_loaded: retained,
            output_samples: retained,
            ..transform::WindowSynthesisWork::default()
        };
        for level in levels {
            let values = u64::try_from(level.width)
                .unwrap_or(u64::MAX)
                .saturating_mul(u64::try_from(level.height).unwrap_or(u64::MAX));
            if level.split.horizontal() {
                work.horizontal_values = work.horizontal_values.saturating_add(values);
            }
            if level.split.vertical() {
                work.vertical_values = work.vertical_values.saturating_add(values);
            }
            // Both directions together update each value once in each step.
            let updates = values.saturating_mul(steps);
            work.lifting_updates =
                work.lifting_updates
                    .saturating_add(if level.split == Split::Joint {
                        updates
                    } else {
                        updates / 2
                    });
        }
        self.add_synthesis(&work);
        self.dwt_samples = self.dwt_samples.saturating_add(retained);
        self.full_synthesis_component_tiles = self.full_synthesis_component_tiles.saturating_add(1);
    }
}

/// A caller's stop flag and whether a check found it set. A check that finds
/// it set fails with an error that is never returned: the decode reports
/// that it stopped instead, even if the caller clears the flag again.
pub(crate) struct Stop<'a> {
    flag: Option<&'a AtomicBool>,
    observed: AtomicBool,
    /// The checks made, which a test can count.
    #[cfg(test)]
    checks: core::sync::atomic::AtomicUsize,
}

impl<'a> Stop<'a> {
    pub(crate) fn new(flag: Option<&'a AtomicBool>) -> Self {
        Self {
            flag,
            observed: AtomicBool::new(false),
            #[cfg(test)]
            checks: core::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        #[cfg(test)]
        self.checks.fetch_add(1, Ordering::Relaxed);
        if self.flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            self.observed.store(true, Ordering::Relaxed);
            return Err(general_unsupported(
                None,
                UnsupportedConstruct::PacketDecode,
                "the general Part 1 decode was stopped",
            ));
        }
        Ok(())
    }

    fn observed(&self) -> bool {
        self.observed.load(Ordering::Relaxed)
    }
}

/// Where a decode reads tile-part payloads: from the codestream bytes, or
/// from the positioned source of a [`crate::GeneralPart1Source`] whose
/// compact header bytes stand in for the codestream.
#[derive(Clone, Copy)]
pub(crate) enum TilePayloads<'a> {
    Input,
    Source {
        source: &'a dyn source::CodestreamSource,
        /// Each tile's tile-part payloads in codestream order.
        spans: &'a HeaderMap<u16, Vec<SourcePayloadSpan>>,
    },
}

/// Decode a codestream admitted by [`plan_general_part1_codestream`] from the
/// same `input` and `codestream`, as [`decode_general_part1_request`] does,
/// under `control`. Returns `Ok(None)` when the stop flag was found set.
pub fn decode_general_part1_controlled(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
    control: GeneralPart1Control<'_>,
) -> Result<Option<DecodedImage>> {
    Ok(
        decode_general_part1_controlled_with_work(input, codestream, admission, request, control)?
            .map(|(image, _)| image),
    )
}

/// [`decode_general_part1_controlled`], with the decode's work.
pub fn decode_general_part1_controlled_with_work(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
    control: GeneralPart1Control<'_>,
) -> Result<Option<(DecodedImage, GeneralPart1Work)>> {
    check_admission_owner(input, codestream, admission)?;
    decode_admitted_controlled(
        input,
        codestream,
        admission.admitted_tiles(),
        request,
        TilePayloads::Input,
        control,
        None,
    )
}

/// [`decode_admitted`] under `control`, reporting a stop as `Ok(None)`,
/// with the decode's work. A decode given `reuse` decodes the tiles whose
/// plans it kept from those plans, takes its storage from what it kept, and
/// keeps new plans and its storage for the next request.
pub(crate) fn decode_admitted_controlled(
    input: &[u8],
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
    payloads: TilePayloads<'_>,
    control: GeneralPart1Control<'_>,
    reuse: Option<&SourceReuse>,
) -> Result<Option<(DecodedImage, GeneralPart1Work)>> {
    let stop = Stop::new(control.stop);
    let storage = control.storage.map(|storage| &storage.0).or(reuse);
    match decode_admitted_with_work(
        input,
        codestream,
        tiles,
        request,
        payloads,
        &stop,
        control.threads,
        TileReuse {
            plans: reuse,
            storage,
        },
    ) {
        Ok(image) => Ok(Some(image)),
        Err(_) if stop.observed() => Ok(None),
        Err(error) => Err(error),
    }
}

/// Caller-owned rows of one plane of a [`GeneralPart1Target`]: `height` rows
/// of `width` packed samples or pixels, each row starting `stride_bytes`
/// after the one before. Bytes between rows are never written.
#[derive(Debug)]
pub struct GeneralPart1PlaneMut<'a> {
    pub samples: &'a mut [u8],
    pub stride_bytes: usize,
    pub width: u32,
    pub height: u32,
}

/// The rows a decode into a [`GeneralPart1Target`] writes.
#[derive(Debug)]
pub enum GeneralPart1Rows<'a, 'b> {
    /// One plane per selected component, in request order, each holding
    /// that component's samples as the matching [`DecodedComponent`] packs
    /// them.
    Planes(&'a mut [GeneralPart1PlaneMut<'b>]),
    /// One plane of pixels, each holding a sample of every selected
    /// component in request order. Every selected component must have the
    /// same dimensions and packed sample size.
    Interleaved(GeneralPart1PlaneMut<'b>),
}

/// Caller-owned storage for a general Part 1 decode, with the image
/// description that the caller expects [`DecodedImage`] to report for the
/// same request.
#[derive(Debug)]
pub struct GeneralPart1Target<'a, 'b> {
    /// The image width and height at the requested resolution and region.
    pub width: u32,
    pub height: u32,
    /// The precision and signedness of the first selected component.
    pub bits_per_sample: u8,
    pub signed: bool,
    pub rows: GeneralPart1Rows<'a, 'b>,
}

/// What a decode into a [`GeneralPart1Target`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneralPart1Written {
    /// Every needed tile decoded and every selected sample was written, with
    /// the decode's work.
    Written(GeneralPart1Work),
    /// The stop flag was found set. Nothing was written.
    Stopped,
    /// The target does not hold the request's output exactly as the owned
    /// decode describes it: its description, its plane count or dimensions,
    /// a packed sample size, or the room its rows need. Nothing was decoded
    /// or written.
    Mismatched,
}

/// Decode a codestream admitted by [`plan_general_part1_codestream`] from the
/// same `input` and `codestream`, as [`decode_general_part1_controlled`]
/// does, and write the samples straight into `target`.
///
/// The request and the target are checked before any tile is decoded, so a
/// request the owned decode refuses before its first tile is refused here
/// with the same error, and a target that does not match the output is
/// reported as [`GeneralPart1Written::Mismatched`]. The target is written
/// only after every needed tile has decoded: a failed or stopped decode
/// leaves it unchanged. Each tile's samples are kept until then and written
/// straight into the target's rows, so the decode allocates no output
/// planes of its own. The written samples equal the owned decode's,
/// byte for byte, and the work equals its work.
pub fn decode_general_part1_controlled_into(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
    control: GeneralPart1Control<'_>,
    target: GeneralPart1Target<'_, '_>,
) -> Result<GeneralPart1Written> {
    check_admission_owner(input, codestream, admission)?;
    decode_admitted_controlled_into(
        input,
        codestream,
        admission.admitted_tiles(),
        request,
        TilePayloads::Input,
        control,
        None,
        target,
    )
}

/// [`decode_admitted_controlled`] writing into `target`, as
/// [`decode_general_part1_controlled_into`] describes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_admitted_controlled_into(
    input: &[u8],
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
    payloads: TilePayloads<'_>,
    control: GeneralPart1Control<'_>,
    reuse: Option<&SourceReuse>,
    target: GeneralPart1Target<'_, '_>,
) -> Result<GeneralPart1Written> {
    let stop = Stop::new(control.stop);
    let storage = control.storage.map(|storage| &storage.0).or(reuse);
    let resolved = resolve_bounded_request(codestream, tiles, request)?;
    let Some(rows) = TargetRows::new(tiles.image_siz(codestream), &resolved, target)? else {
        return Ok(GeneralPart1Written::Mismatched);
    };
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(resolved.needed.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    let mut work = GeneralPart1Work::default();
    let keep = |tile: GeneralPart1Tile, (samples, tile_work): TileSamples| -> Result<()> {
        work.add(&tile_work);
        decoded.push((tile, samples));
        Ok(())
    };
    let tile_decode = TileDecode {
        input,
        codestream,
        payloads,
        transforms: tiles.transforms,
        points: tiles.points,
        offsets: tiles.offsets,
        quantisers: tiles.quantisers,
        masks: tiles.masks,
        stop: &stop,
        selections: &resolved.selections,
        selected: &resolved.outputs,
        request,
        region: resolved.region,
        reuse: TileReuse {
            plans: reuse,
            storage,
        },
    };
    match tile_decode.run(&resolved.needed, control.threads, keep) {
        Ok(()) => {}
        Err(_) if stop.observed() => return Ok(GeneralPart1Written::Stopped),
        Err(error) => return Err(error),
    }
    rows.write(
        tiles.image_siz(codestream),
        &resolved,
        request.discard_levels,
        &decoded,
    )?;
    Ok(GeneralPart1Written::Written(work))
}

impl GeneralPart1Admission {
    /// The admitted tiles, for decodes of an admitted source.
    pub(crate) fn admitted_tiles(&self) -> AdmittedTiles<'_> {
        AdmittedTiles {
            tiles: &self.tiles,
            transforms: self.transforms.as_deref(),
            points: self.points.as_deref(),
            offsets: self.offsets.as_deref(),
            quantisers: self.quantisers.as_deref(),
            masks: self.masks.as_deref(),
        }
    }

    /// SIZ as the decoded image has it. Where the codestream uses the multiple
    /// component transformation of ISO/IEC 15444-2, its components are the
    /// reconstructed image components of CBD (J.2.1), which a request
    /// selects and a decode returns, instead of the codestream components.
    /// Where it uses non-linear point transformations, they have the depths
    /// that those give them (K.1.3).
    pub fn image_siz(&self) -> &SizMarker {
        self.points
            .as_ref()
            .map(|points| points.image_siz())
            .or(self
                .transforms
                .as_ref()
                .map(|transforms| transforms.image_siz()))
            .unwrap_or(&self.siz)
    }

    /// Whether some tile applies a component transform of ISO/IEC 15444-2.
    pub(crate) fn applies_array_transform(&self) -> bool {
        self.tiles.iter().any(|tile| tile.array_transform.is_some())
    }

    /// True when some tile's COD selects a multiple component transform.
    pub fn component_transform(&self) -> bool {
        self.tiles
            .iter()
            .any(|tile| tile.component_transform || tile.array_transform.is_some())
    }
}

/// The tiles of the SIZ tile grid that meet the image area, each as its
/// image-relative intersection with the image area (B.3, B-7 to B-10).
pub fn tile_regions(codestream: &Codestream) -> Result<Vec<TileRect>> {
    tile_rects(codestream)
}

/// Decode a codestream admitted by [`plan_general_part1_codestream`] from the
/// same `input` and `codestream`, as `request` asks.
///
/// A reduced request returns each image-component at resolution
/// `N_L - discard_levels` of its tile-components: tile-component bounds and
/// image-component bounds are both divided by `2^discard_levels` with
/// ceiling (B-14), so the reduced tile-components still partition the
/// reduced image-component, and only the retained resolutions are entropy
/// decoded and synthesised. The reported width and height are those of the
/// image area reduced the same way. Packet headers of every resolution are
/// still parsed in every tile, so damaged packet data fails closed.
///
/// A request with a region decodes only the tiles whose retained
/// tile-components meet the region's projection on some selected component,
/// and in them only the code-blocks whose coefficients reach that projection
/// through wavelet synthesis (F.3). Every returned sample equals the same
/// sample of the whole-image decode at that resolution. Packets of tiles
/// outside the region are not read, so damage there is not detected.
pub fn decode_general_part1_request(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
) -> Result<DecodedImage> {
    check_admission_owner(input, codestream, admission)?;
    decode_admitted(
        input,
        codestream,
        admission.admitted_tiles(),
        request,
        TilePayloads::Input,
        &Stop::new(None),
        1,
    )
}

/// The largest `discard_levels` that `request` may ask for:
/// [`levels`](GeneralPart1ReductionLimit::levels) of
/// [`general_part1_reduction_limit`].
pub fn general_part1_decomposition_levels(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
) -> Result<u8> {
    general_part1_reduction_limit(input, codestream, admission, request).map(|limit| limit.levels)
}

/// How far a request can reduce, and why no further.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralPart1ReductionLimit {
    /// The most levels that the request can discard.
    pub levels: u8,
    /// The fewest decomposition levels that a tile-component has. There are
    /// more of them than `levels` only where a decomposition level of ISO/IEC
    /// 15444-2 Annex F splits one direction alone, which no reduction passes.
    pub decomposition_levels: u8,
}

/// Find the limit of a reduction among the tile-components `request`
/// reconstructs. Without a region every tile counts. With one, only the tiles
/// that hold a sample of a selected component inside the region at full
/// resolution count, since a request reads no other tile at any reduction;
/// when no tile does, every tile counts. The request's own `discard_levels` is
/// ignored.
pub fn general_part1_reduction_limit(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
) -> Result<GeneralPart1ReductionLimit> {
    check_admission_owner(input, codestream, admission)?;
    let siz = &codestream.siz;
    let tiles = admission.admitted_tiles();
    let image_siz = tiles.image_siz(codestream);
    let selected = selected_components(image_siz, request.components)?;
    let scope = CodestreamPacketScope::new(input, codestream, None);
    let headers = scope.effective_headers()?;
    // The selected components' projections of the region at full
    // resolution. A tile outside them at full resolution is outside them at
    // every reduction, because each projection divides its edges with
    // ceiling (B-14), which keeps their order.
    let projections = match request.region {
        None => None,
        Some(region) => {
            let region = request_region(siz, Some(region))?;
            let outputs = decode_set(&selected, false);
            let windows = region_windows(image_siz, region, &outputs, 0)?;
            Some((outputs, windows))
        }
    };
    let selections = tiles.select(&admission.tiles, &selected)?;
    // A tile whose transform reads no codestream component limits nothing.
    let unlimited = GeneralPart1ReductionLimit {
        levels: MAX_DECOMPOSITION_LEVELS,
        decomposition_levels: MAX_DECOMPOSITION_LEVELS,
    };
    let fewer = |one: GeneralPart1ReductionLimit, other: GeneralPart1ReductionLimit| {
        GeneralPart1ReductionLimit {
            levels: one.levels.min(other.levels),
            decomposition_levels: one.decomposition_levels.min(other.decomposition_levels),
        }
    };
    let mut fewest = unlimited;
    let mut fewest_touched: Option<GeneralPart1ReductionLimit> = None;
    for tile in &admission.tiles {
        let styles =
            tile_component_styles(&headers.state, siz.component_count(), tile.rect.tile_index)?;
        let mut tile_fewest = unlimited;
        for index in tile_decode_set(
            *tile,
            &selections,
            &selected,
            request.before_component_transform,
        )? {
            let style = styles
                .get(usize::from(index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let levels = headers
                .state
                .decompositions
                .as_ref()
                .and_then(|decompositions| decompositions.structure(tile.rect.tile_index, index))
                .map_or(style.decomposition_levels, |structure| {
                    structure.reducible_levels()
                });
            let limit = GeneralPart1ReductionLimit {
                levels,
                decomposition_levels: style.decomposition_levels,
            };
            tile_fewest = fewer(tile_fewest, limit);
        }
        fewest = fewer(fewest, tile_fewest);
        if let Some((outputs, windows)) = &projections
            && tile_meets_region(image_siz, tile.rect, outputs, windows, 0)?
        {
            fewest_touched =
                Some(fewest_touched.map_or(tile_fewest, |touched| fewer(touched, tile_fewest)));
        }
    }
    Ok(fewest_touched.unwrap_or(fewest))
}

/// True when the effective COD of any tile of `codestream`, parsed from
/// `input`, selects a multiple component transform (A.6.1, G.1). Tile-header
/// COD segments override the main header's for their tile (A.6).
pub fn signals_component_transform(input: &[u8], codestream: &Codestream) -> Result<bool> {
    let siz = &codestream.siz;
    let tiles = siz
        .tile_count_x()?
        .checked_mul(siz.tile_count_y()?)
        .ok_or(CodestreamError::SizeOverflow)?;
    let scope = CodestreamPacketScope::new(input, codestream, None);
    let headers = scope.effective_headers()?;
    for tile_index in 0..tiles {
        let tile_index = u16::try_from(tile_index).map_err(|_| CodestreamError::SizeOverflow)?;
        let styles = tile_component_styles(&headers.state, siz.component_count(), tile_index)?;
        if styles
            .first()
            .is_some_and(|style| style.multiple_component_transform)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_admission_owner(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
) -> Result<()> {
    if admission.siz != codestream.siz
        || admission.input_len != input.len()
        || admission.marker_segments != codestream.markers.len()
        || admission.header_digest != header_digest(input, codestream)
    {
        return Err(foreign_admission());
    }
    Ok(())
}

fn foreign_admission() -> CodestreamError {
    invalid(
        None,
        None,
        "the general Part 1 admission was resolved from another codestream",
    )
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
    decode_admitted(
        input,
        &codestream,
        AdmittedTiles {
            tiles: &tiles,
            transforms: None,
            points: None,
            offsets: None,
            quantisers: None,
            masks: None,
        },
        GeneralPart1Request {
            components,
            max_layers,
            ..GeneralPart1Request::default()
        },
        TilePayloads::Input,
        &Stop::new(None),
        1,
    )
}

/// Admit a codestream tile by tile. With `input`, tile-header markers are
/// resolved; without it, they are refused.
fn admit(input: Option<&[u8]>, codestream: &Codestream) -> Result<Vec<GeneralPart1Tile>> {
    admit_with_part2(input, codestream, None).map(|admitted| admitted.tiles)
}

/// What an admission resolves.
struct Admitted {
    tiles: Vec<GeneralPart1Tile>,
    transforms: Option<ComponentTransforms>,
    points: Option<PointTransforms>,
    offsets: Option<DcOffsets>,
    quantisers: Option<Quantisers>,
    masks: Option<VisualMasks>,
}

/// [`admit`], resolving the extensions of `part2` for each tile. Without
/// `part2` a codestream that uses one is refused.
fn admit_with_part2(
    input: Option<&[u8]>,
    codestream: &Codestream,
    part2: Option<&Part2Signalling>,
) -> Result<Admitted> {
    // An HTJ2K codestream is admitted when its CAP marker declares Part 15
    // alone. Ccap^15 bits 14 and 15 then declare the code-block population:
    // HTONLY, HTDECLARED or MIXED (ISO/IEC 15444-15 clauses 8.2 and A.3.2,
    // PDF pages 31 and 36), and each tile-component's SPcod/SPcoc selects
    // classic, HT or mixed code-blocks within it (clause A.4, PDF pages
    // 37–38).
    let part15_mode = if codestream.kind == CodestreamKind::Htj2k {
        let capability = codestream
            .capability
            .as_ref()
            .filter(|capability| {
                capability
                    .parameters
                    .iter()
                    .all(|item| item.index == 15 || (item.index == 2 && part2.is_some()))
            })
            .and_then(|capability| capability.part15)
            .ok_or_else(|| {
                general_unsupported(
                    Some(Marker::Cap),
                    UnsupportedConstruct::MarkerSegment,
                    "the general Part 1 path admits a CAP marker declaring Part 15 alone",
                )
            })?;
        Some(capability.code_block_mode)
    } else {
        None
    };
    let siz = &codestream.siz;
    // A codestream that flags Part 2 capabilities but has the structure of a
    // supported Part 1 profile uses none of them. One that uses an extension
    // was refused when its SIZ was parsed.
    if part2.is_none()
        && siz.capabilities & super::part2::PART2_RSIZ_BIT != 0
        && !input.is_some_and(|input| super::is_algorithmic_baseline_codestream(input, codestream))
    {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::Part2Capabilities,
            super::part2::declared_refusal(siz.capabilities),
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
                "the general Part 1 path admits 1- to 32-bit components",
            ));
        }
        let plane_samples = image_component_samples(siz, component);
        // Each request is bounded by what it decodes, not by the image.
        if plane_samples == 0 {
            return Err(general_unsupported(
                Some(Marker::Siz),
                UnsupportedConstruct::PacketDecode,
                "the general Part 1 path decodes components that hold samples",
            ));
        }
    }
    reject_unadmitted_markers(codestream, input.is_some(), part2.is_some())?;

    let rects = tile_rects(codestream)?;
    // Admission resolves and validates every tile-component, including those
    // with no samples, which the sample bounds above do not count.
    let image_components = part2
        .and_then(Part2Signalling::component_depths)
        .map_or(0, <[_]>::len);
    let components = siz.components.len().max(image_components);
    let tile_components = (rects.len() as u64).saturating_mul(components as u64);
    if tile_components > MAX_GENERAL_PART1_TILE_COMPONENTS {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path admits at most 4 Mi tile-components",
        ));
    }
    validate_tile_parts(codestream, &rects)?;
    let resolved = input
        .map(|input| {
            Ok::<_, CodestreamError>((
                EffectiveProgressionHeaders::new(input, codestream)?,
                Maxshifts::resolve(input, codestream)?,
            ))
        })
        .transpose()?;
    // Without the codestream bytes only the main-header styles are known.
    let main_styles = match resolved {
        Some(_) => Vec::new(),
        None => {
            let styles = codestream.try_effective_coding_styles()?.ok_or_else(|| {
                invalid(
                    None,
                    Some(Marker::Cod),
                    "COD is required in the main header",
                )
            })?;
            validate_tile_component_styles(siz, &styles, part15_mode)?;
            validate_header_only_progression(codestream, &styles)?;
            styles
        }
    };

    let mut unplaced = resolved
        .as_ref()
        .and_then(|(headers, _)| headers.state.precinct_quantisers.as_ref())
        .map(PrecinctQuantisers::unplaced)
        .transpose()?;
    let mut transforms = part2
        .filter(|part2| part2.uses_component_transforms())
        .map(component_transform::Resolver::new)
        .transpose()?;
    let masks = part2.map(VisualMasks::resolve).transpose()?.flatten();
    let mut tiles = Vec::new();
    tiles
        .try_reserve_exact(rects.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for rect in rects {
        let tile_styles;
        let styles = match &resolved {
            Some((headers, maxshifts)) => {
                let state = &headers.state;
                tile_styles = tile_component_styles(state, siz.component_count(), rect.tile_index)?;
                validate_tile_component_styles(siz, &tile_styles, part15_mode)?;
                tile_component_quantization(state, rect.tile_index, &tile_styles, maxshifts)?;
                validate_tile_progression(headers, codestream, rect.tile_index, &tile_styles)?;
                tile_styles.as_slice()
            }
            None => main_styles.as_slice(),
        };
        // A tile-component may hold no samples (B-12); it then has no
        // precincts and no packets (B-16, B.6). The topology still validates
        // its geometry here so that admission and decode agree.
        let mut decompositions = TileDecompositions::new(
            resolved
                .as_ref()
                .and_then(|(headers, _)| headers.state.decompositions.as_ref()),
            rect.tile_index,
        );
        for (index, style) in (0..siz.component_count()).zip(styles) {
            let topology = Part1PrecinctTopology::with_decomposition(
                siz,
                rect,
                index,
                *style,
                decompositions.get(index)?,
            )?;
            if let Some(unplaced) = &mut unplaced {
                unplaced.place(rect.tile_index, index, &topology);
            }
            if let Some(masks) = &masks {
                masks.check(
                    rect.tile_index,
                    index,
                    style.decomposition_levels,
                    style.transform == WaveletTransform::Reversible53,
                )?;
            }
        }
        let first = styles.first().ok_or(CodestreamError::SizeOverflow)?;
        let array_transform = match &mut transforms {
            Some(resolver) => {
                let irreversible = styles
                    .iter()
                    .map(|style| style.transform == WaveletTransform::Irreversible97)
                    .collect_header()?;
                resolver.tile(rect.tile_index, &irreversible)?
            }
            None => None,
        };
        tiles.push(GeneralPart1Tile {
            rect,
            component_transform: applies_component_transform(siz, first),
            array_transform,
        });
    }
    if let Some(unplaced) = unplaced {
        unplaced.finish()?;
    }
    let transforms = transforms.map(component_transform::Resolver::finish);
    let points = match part2 {
        Some(part2) => PointTransforms::resolve(
            part2,
            transforms
                .as_ref()
                .map_or(siz, ComponentTransforms::image_siz),
            tiles.len(),
        )?,
        None => None,
    };
    if let Some(part2) = part2 {
        precinct_length::check(part2, codestream)?;
    }
    Ok(Admitted {
        tiles,
        transforms,
        points,
        offsets: part2.map(DcOffsets::resolve).transpose()?.flatten(),
        quantisers: part2.map(Quantisers::resolve).transpose()?.flatten(),
        masks,
    })
}

/// True when the component transform that COD selects applies to components 0
/// to 2 of `siz`. The one component of a classic codestream has nothing to
/// transform, so its COD flag has no effect; HTJ2K that flags it is refused.
pub(crate) fn applies_component_transform(siz: &SizMarker, style: &CodingStyleMarker) -> bool {
    style.multiple_component_transform && (siz.components.len() != 1 || signals_part15(siz))
}

/// True when SIZ signals the capabilities of HTJ2K.
fn signals_part15(siz: &SizMarker) -> bool {
    siz.capabilities & super::PART15_RSIZ_MASK != 0
}

/// Check the effective coding style of every component of one tile. COC may
/// give each component its own decomposition levels, code-block size and
/// style, wavelet transform and precincts (A.6.2); progression, layers,
/// packet markers and the component transform come from COD. The RCT is
/// used only with the 5-3 transform and the ICT only with the 9-7 transform
/// (G.2 and G.3, PDF pages 154–155), so components 0 to 2 must share one
/// wavelet transform when COD selects a component transform.
fn validate_tile_component_styles(
    siz: &SizMarker,
    styles: &[CodingStyleMarker],
    part15_mode: Option<Part15CodeBlockMode>,
) -> Result<()> {
    let first = *styles.first().ok_or(CodestreamError::SizeOverflow)?;
    let mut previous = None;
    for style in styles {
        if previous != Some(*style) {
            validate_tile_coding_style(siz, *style, part15_mode)?;
            previous = Some(*style);
        }
    }
    if first.multiple_component_transform
        && let Some([y, u, v]) = styles
            .get(..3)
            .and_then(|styles| <&[_; 3]>::try_from(styles).ok())
        && (y.transform != u.transform || y.transform != v.transform)
    {
        return Err(invalid(
            None,
            Some(Marker::Coc),
            "the multiple component transform requires one wavelet transform on components 0 to 2",
        ));
    }
    Ok(())
}

/// The bit-planes that a sub-band of `available` magnitude bit-planes codes,
/// with any Maxshift added, if the classic Tier-1 coefficient store holds
/// them.
pub(crate) fn coded_bitplanes(available: u8, shift: Option<u8>) -> Result<u8> {
    if shift.is_none() && available > MAX_CLASSIC_MAGNITUDE_BITPLANES {
        return Err(general_unsupported(
            Some(Marker::Qcd),
            UnsupportedConstruct::Tier1Decode,
            "sub-band magnitude bit-plane count exceeds the classic coefficient store",
        ));
    }
    bounded_maxshift_available_bitplanes(available, shift)
}

/// Check one tile's progression volumes against B.12.1.3 and B.12.1.4 (PDF
/// page 97): RPCL and PCRL need power-of-two sampling separations in every
/// component they cover. The packet walker applies the same rule. When every
/// separation is a power of two there is nothing to check, and the tile's
/// volumes are not resolved; otherwise the tile-parts are taken from the
/// headers' per-tile grouping, so admission stays linear in the tile-parts.
fn validate_tile_progression(
    headers: &EffectiveProgressionHeaders,
    codestream: &Codestream,
    tile_index: u16,
    styles: &[CodingStyleMarker],
) -> Result<()> {
    if all_separations_are_powers_of_two(&codestream.siz) {
        return Ok(());
    }
    let first = styles.first().ok_or(CodestreamError::SizeOverflow)?;
    let max_resolution_end = styles
        .iter()
        .map(|style| style.decomposition_levels)
        .max()
        .ok_or(CodestreamError::SizeOverflow)?
        .checked_add(1)
        .ok_or(CodestreamError::SizeOverflow)?;
    let volumes = effective_progression_volumes_for_tile(
        &headers.state,
        headers.tile_parts(tile_index),
        codestream,
        tile_index,
        first.layers,
        max_resolution_end,
    )?;
    let component_count = codestream.siz.component_count();
    for volume in volumes {
        validate_spatial_progression_separations(
            &codestream.siz,
            volume.progression_order,
            volume.component_start.min(component_count),
            volume.component_end.min(component_count),
            volume.marker_offset,
        )?;
    }
    Ok(())
}

fn all_separations_are_powers_of_two(siz: &SizMarker) -> bool {
    siz.components.iter().all(|component| {
        component.horizontal_separation.is_power_of_two()
            && component.vertical_separation.is_power_of_two()
    })
}

/// The header-only form of [`validate_tile_progression`]. It can read the
/// COD progression order but not POC volumes, so a main-header POC over a
/// component with a separation that is not a power of two is refused as
/// needing the codestream bytes.
fn validate_header_only_progression(
    codestream: &Codestream,
    styles: &[CodingStyleMarker],
) -> Result<()> {
    let siz = &codestream.siz;
    if all_separations_are_powers_of_two(siz) {
        return Ok(());
    }
    if codestream
        .markers
        .iter()
        .any(|segment| segment.marker == Marker::Poc)
    {
        return Err(general_unsupported(
            Some(Marker::Poc),
            UnsupportedConstruct::MarkerSegment,
            "POC volumes over separations that are not powers of two need the codestream bytes for general Part 1 admission",
        ));
    }
    let first = styles.first().ok_or(CodestreamError::SizeOverflow)?;
    validate_spatial_progression_separations(
        siz,
        first.progression_order,
        0,
        siz.component_count(),
        None,
    )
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

/// Whether every component of the image holds at most
/// [`MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES`] samples on its own grid.
///
/// The admission and the requests of this module do not need this: a request
/// is bounded by the window it decodes. Callers whose whole-image decodes
/// keep that per-component cap check it here.
pub fn general_part1_components_are_bounded(siz: &SizMarker) -> bool {
    siz.components.iter().all(|component| {
        image_component_samples(siz, component) <= MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES
    })
}

/// Samples in one image-component.
fn image_component_samples(siz: &SizMarker, component: &ComponentParameters) -> u64 {
    let (width, height) = image_component_dimensions(siz, component);
    width * height
}

/// Check one tile's effective coding style. `part15_mode` is the Ccap^15
/// code-block population of an HTJ2K codestream and `None` for a Part 1
/// codestream. In an HTJ2K codestream SPcod/SPcoc bits 6 and 7 select the
/// tile-component's code-blocks (ISO/IEC 15444-15 clause A.4, Tables A.3 and
/// A.4, PDF pages 37–38):
///
/// - `01`: HT code-blocks only, with bit 3 the only other defined bit;
/// - `11`: mixed classic and HT code-blocks, where bits 0 and 2 are reserved
///   because classic code-blocks there use neither selective arithmetic
///   coding bypass nor termination on each coding pass;
/// - `00`: classic code-blocks only, which Ccap^15 admits with the HTDECLARED
///   and MIXED populations. With HTONLY they are refused.
fn validate_tile_coding_style(
    siz: &SizMarker,
    coding_style: CodingStyleMarker,
    part15_mode: Option<Part15CodeBlockMode>,
) -> Result<()> {
    let style = coding_style.code_block_style;
    let classic = match (part15_mode, style & 0xc0) {
        (Some(_), 0x40) => {
            if style & !(0x40 | 0x08) != 0 {
                return Err(invalid(
                    None,
                    Some(Marker::Cod),
                    "SPcod/SPcoc uses bits reserved for HT code-blocks",
                ));
            }
            false
        }
        (Some(Part15CodeBlockMode::HtDeclared), 0xc0) => {
            return Err(invalid(
                None,
                Some(Marker::Cap),
                "Ccap^15 declares tile-component-homogeneous coding but SPcod/SPcoc enables mixed coding",
            ));
        }
        (Some(_), 0xc0) => {
            if style & 0x05 != 0 {
                return Err(invalid(
                    None,
                    Some(Marker::Cod),
                    "SPcod/SPcoc uses bits reserved for mixed code-blocks",
                ));
            }
            // Bits 1, 4 and 5 apply to the classic code-blocks.
            if !classic_tier1_code_block_style_supported(style & 0x3f) {
                return Err(general_unsupported(
                    Some(Marker::Cod),
                    UnsupportedConstruct::Tier1Decode,
                    "the code-block style sets bits outside Part 1",
                ));
            }
            false
        }
        (Some(Part15CodeBlockMode::HtDeclared | Part15CodeBlockMode::Mixed), 0x00) | (None, _) => {
            true
        }
        // With bit 6 clear the value keeps its Part 1 meaning (A.4), in
        // which bit 7 is reserved (ISO/IEC 15444-1 Table A.19, PDF page 49),
        // so no population admits it.
        (Some(_), 0x80) => {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "SPcod/SPcoc sets bit 7 without bit 6",
            ));
        }
        (Some(_), _) => {
            return Err(general_unsupported(
                Some(Marker::Cod),
                UnsupportedConstruct::HtBlockDecode,
                "the general Part 1 path refuses this SPcod/SPcoc coding method under the Ccap^15 population",
            ));
        }
    };
    // In an HTJ2K codestream SPcod/SPcoc bits 6 and 7, not the codestream
    // kind, select classic code-blocks.
    if classic {
        if part15_mode.is_none() && coding_style.entropy_coder != EntropyCoder::ClassicTier1 {
            return Err(general_unsupported(
                Some(Marker::Cod),
                UnsupportedConstruct::EntropyCoder,
                "the general Part 1 path decodes classic Tier-1 code-blocks only",
            ));
        }
        if !classic_tier1_code_block_style_supported(style) {
            return Err(general_unsupported(
                Some(Marker::Cod),
                UnsupportedConstruct::Tier1Decode,
                "the code-block style sets bits outside Part 1",
            ));
        }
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
    if applies_component_transform(siz, &coding_style) {
        let [first, second, third, ..] = siz.components.as_slice() else {
            return Err(invalid(
                None,
                Some(Marker::Cod),
                "the multiple component transform requires at least three components",
            ));
        };
        // G.2 and G.3 require one precision. The reversible transform adds
        // integers, which each component's own precision then clamps, so it
        // also decodes narrow components of unequal precision in a classic
        // codestream.
        let clamped = !signals_part15(siz)
            && coding_style.transform == WaveletTransform::Reversible53
            && [first, second, third]
                .iter()
                .all(|component| component.bits_per_sample <= MAX_NARROW_PRECISION);
        if !clamped
            && (first.bits_per_sample != second.bits_per_sample
                || first.bits_per_sample != third.bits_per_sample)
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
    let groups = RetainedTilePartGroups::new(&codestream.tiles)?;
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
    // One pass over each marker list rather than a search per component,
    // so a tile costs time linear in its components and COC segments. The
    // lists are applied from last to first so that the first COC for a
    // component wins, as `EffectiveHeaderState::coding_style` resolves it.
    let tile = state.tiles.get(&tile_index);
    let default = tile.and_then(|tile| tile.cod).unwrap_or(state.main.cod);
    let mut styles = Vec::new();
    styles
        .try_reserve_exact(usize::from(component_count))
        .map_err(|_| CodestreamError::allocation_failed())?;
    styles.resize(usize::from(component_count), default);
    if tile.is_none_or(|tile| tile.cod.is_none()) {
        for coc in state.main.coc.iter().rev() {
            if let Some(style) = styles.get_mut(usize::from(coc.component_index)) {
                *style = coc.coding_style;
            }
        }
    }
    for coc in tile.into_iter().flat_map(|tile| tile.coc.iter().rev()) {
        if let Some(style) = styles.get_mut(usize::from(coc.component_index)) {
            *style = coc.coding_style;
        }
    }
    if let Some(decompositions) = &state.decompositions {
        for (component, style) in (0..component_count).zip(&mut styles) {
            if let Some(structure) = decompositions.structure(tile_index, component) {
                style.decomposition_levels = structure.level_count();
            }
        }
    }
    if let Some(kernels) = &state.kernels {
        for (component, style) in (0..component_count).zip(&mut styles) {
            kernels.apply(tile_index, Some(component), style)?;
        }
    }
    Ok(styles)
}

/// The wavelet kernel of each component of `components` in one tile, or `None`
/// for a Part 1 transform. The list is empty when no coding style names one.
fn tile_kernels(
    kernels: Option<&Kernels>,
    tile_index: u16,
    components: &[u16],
) -> Result<Vec<Option<Arc<Kernel>>>> {
    let Some(kernels) = kernels else {
        return Ok(Vec::new());
    };
    components
        .iter()
        .map(|component| Ok(kernels.get(Some(tile_index), Some(*component))?.cloned()))
        .collect()
}

/// The effective quantisation declaration of every component in one tile,
/// resolved in one pass over each marker list as for
/// [`tile_component_styles`].
fn tile_quantization_declarations(
    state: &EffectiveHeaderState,
    component_count: usize,
    tile_index: u16,
) -> Result<Vec<&QuantizationDeclaration>> {
    let tile = state.tiles.get(&tile_index);
    let tile_qcd = tile.and_then(|tile| tile.qcd.as_ref());
    let mut declarations = Vec::new();
    declarations
        .try_reserve_exact(component_count)
        .map_err(|_| CodestreamError::allocation_failed())?;
    declarations.resize(component_count, tile_qcd.unwrap_or(&state.main.qcd));
    if tile_qcd.is_none() {
        for qcc in state.main.qcc.iter().rev() {
            if let Some(declaration) = declarations.get_mut(usize::from(qcc.component_index)) {
                *declaration = &qcc.declaration;
            }
        }
    }
    for qcc in tile.into_iter().flat_map(|tile| tile.qcc.iter().rev()) {
        if let Some(declaration) = declarations.get_mut(usize::from(qcc.component_index)) {
            *declaration = &qcc.declaration;
        }
    }
    Ok(declarations)
}

/// Effective quantisation of every component in one tile (A.6.4, A.6.5):
/// tile QCC, then tile QCD, then main QCC, then main QCD. Each declaration
/// must suit its component's transform and provide every sub-band of the
/// tile-component. Check E-2 at the actual depth of each sub-band.
/// Admission also checks the magnitude store with any Maxshift added.
pub(crate) fn tile_component_quantization<'a>(
    state: &'a EffectiveHeaderState,
    tile_index: u16,
    styles: &[CodingStyleMarker],
    maxshifts: &Maxshifts,
) -> Result<Vec<&'a QuantizationDeclaration>> {
    let declarations = tile_quantization_declarations(state, styles.len(), tile_index)?;
    let mut decompositions = TileDecompositions::new(state.decompositions.as_ref(), tile_index);
    for ((component, declaration), style) in (0..).zip(&declarations).zip(styles) {
        let quantization = &declaration.quantization;
        validate_quantization_transform_compatibility(
            quantization.style,
            style.transform,
            declaration.marker,
            declaration.marker_offset,
        )?;
        let decomposition = decompositions.get(component)?;
        let expected = match &decomposition {
            Some(decomposition) => decomposition.bands().len(),
            None => coding_style_subband_count(*style)?,
        };
        if quantization.style != transform::QuantizationStyle::ScalarDerived
            && declaration.subband_count() < expected
        {
            return Err(invalid(
                Some(declaration.marker_offset),
                Some(declaration.marker),
                "quantisation does not provide every sub-band of its tile-component",
            ));
        }
        let shift = maxshifts.shift(tile_index, component);
        for index in 0..expected {
            let step = quantization
                .resolved_step(index, decomposition.as_deref())
                .map_err(|error| match error {
                    CodestreamError::Unsupported {
                        construct, message, ..
                    } => unsupported(
                        Some(declaration.marker_offset),
                        Some(declaration.marker),
                        construct,
                        message,
                    ),
                    other => other,
                })?;
            let available = step.magnitude_planes(quantization.guard_bits)?;
            coded_bitplanes(available, shift)?;
        }
    }
    Ok(declarations)
}

/// Admit marker segments by where they occur. Tile-header coding,
/// quantisation and progression overrides, and region-of-interest scaling
/// anywhere, are admitted only when their contents can be read.
fn reject_unadmitted_markers(
    codestream: &Codestream,
    tile_headers_readable: bool,
    part2_extensions: bool,
) -> Result<()> {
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
            Marker::Rgn if tile_headers_readable => None,
            Marker::Rgn => Some((
                UnsupportedConstruct::MarkerSegment,
                "region-of-interest scaling needs the codestream bytes for general Part 1 admission",
            )),
            Marker::Cap | Marker::Prf | Marker::Cpf if codestream.kind == CodestreamKind::Htj2k => {
                None
            }
            Marker::Cap
                if part2_extensions && declares_only_part2(codestream.capability.as_ref()) =>
            {
                None
            }
            Marker::Cap | Marker::Prf | Marker::Cpf => Some((
                UnsupportedConstruct::MarkerSegment,
                "capability and profile declarations are outside the general Part 1 path",
            )),
            Marker::Unknown(code) if Marker::Unknown(code).is_reserved_parameterless() => None,
            marker if is_decomposition_segment(marker) && !tile_headers_readable => Some((
                UnsupportedConstruct::Part2Capabilities,
                "an arbitrary decomposition needs the codestream bytes for general Part 1 admission",
            )),
            marker if is_kernel_segment(marker) && !tile_headers_readable => Some((
                UnsupportedConstruct::Part2Capabilities,
                "a wavelet kernel that ATK defines needs the codestream bytes for general Part 1 admission",
            )),
            marker if is_precinct_quantisation_segment(marker) && !tile_headers_readable => Some((
                UnsupportedConstruct::Part2Capabilities,
                "precinct-dependent quantisation needs the codestream bytes for general Part 1 admission",
            )),
            marker if part2_extensions && is_decoded_segment(marker) => None,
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

/// The samples a request reconstructs, as bounded by
/// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`]: `reconstructed` gives
/// the samples reconstructed of one component, and each component of the
/// decode set counts twice when any of them is above 16 bits.
fn weighted_decode_samples(
    siz: &SizMarker,
    decode_set: &[u16],
    mut reconstructed: impl FnMut(&ComponentParameters) -> Result<u64>,
) -> Result<u64> {
    let mut samples = 0_u64;
    let mut wide = false;
    for index in decode_set {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        wide |= component.bits_per_sample > MAX_NARROW_PRECISION;
        samples = samples
            .checked_add(reconstructed(component)?)
            .ok_or(CodestreamError::SizeOverflow)?;
    }
    samples
        .checked_mul(if wide { 2 } else { 1 })
        .ok_or(CodestreamError::SizeOverflow)
}

/// The component indices a request selects, in output order, checked
/// against the SIZ component count.
fn selected_components(siz: &SizMarker, components: Option<&[u16]>) -> Result<Vec<u16>> {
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
    Ok(selected)
}

/// The tiles that [`decode_general_part1_request`] reads for `request`, in
/// the order it decodes them, each as its image-relative intersection with
/// the image area. A request without a region reads every tile; a request
/// with one reads the tiles whose retained tile-components meet the region's
/// projection on some selected component's grid at the requested resolution
/// (B-2, B-12, B-14). It refuses what the decode refuses before reading any
/// packet, except the aggregate decoded-sample bound.
pub fn general_part1_request_tiles(
    input: &[u8],
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
) -> Result<Vec<TileRect>> {
    check_admission_owner(input, codestream, admission)?;
    Ok(
        resolve_request(codestream, admission.admitted_tiles(), request)?
            .needed
            .into_iter()
            .map(|tile| tile.rect)
            .collect(),
    )
}

/// Refuse what the decode of `request` refuses before reading any packet,
/// the aggregate decoded-sample bound included, so that a caller that keeps
/// the request allocates no output for a decode that cannot run.
pub fn check_general_part1_request(
    codestream: &Codestream,
    admission: &GeneralPart1Admission,
    request: GeneralPart1Request<'_>,
) -> Result<()> {
    resolve_bounded_request(codestream, admission.admitted_tiles(), request).map(|_| ())
}

/// A request resolved against its admitted tiles: the selected components,
/// the region and its reduced size, one window per distinct selected
/// component, and the tiles the decode reads.
struct ResolvedRequest {
    selected: Vec<u16>,
    region: ReferenceGridRect,
    width: u64,
    height: u64,
    outputs: Vec<u16>,
    windows: Vec<ReducedWindow>,
    needed: Vec<GeneralPart1Tile>,
    /// What the Part 2 component transforms of the `needed` tiles do for the
    /// request.
    selections: Selections,
}

fn resolve_request(
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
) -> Result<ResolvedRequest> {
    let siz = tiles.image_siz(codestream);
    let selected = selected_components(siz, request.components)?;
    let discard_levels = request.discard_levels;
    if discard_levels > MAX_DECOMPOSITION_LEVELS {
        return Err(reduction_beyond_decomposition_levels());
    }
    if request.before_component_transform
        && tiles.tiles.iter().any(|tile| tile.component_transform)
        && selected.iter().any(|index| matches!(index, 1 | 2))
    {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::Transform,
            "components 1 and 2 of a tile with a component transform are not returned before the inverse transform",
        ));
    }
    if request.before_component_transform
        && tiles
            .tiles
            .iter()
            .any(|tile| tile.array_transform.is_some())
    {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::Transform,
            "codestream components are not returned before a Part 2 component transform",
        ));
    }
    if request.before_component_transform && tiles.points.is_some() {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::Transform,
            "codestream components are not returned before a Part 2 point transform",
        ));
    }
    if request.before_component_transform && tiles.offsets.is_some() {
        return Err(general_unsupported(
            Some(Marker::Cod),
            UnsupportedConstruct::Transform,
            "codestream components are not returned before a Part 2 DC offset",
        ));
    }

    let region = request_region(siz, request.region)?;
    let (width, height) = ReducedWindow::new(region, 1, 1, discard_levels)?.dimensions()?;
    // One packed image-component plane per distinct selected component, at
    // the requested resolution, covering the region's projection.
    let outputs = decode_set(&selected, false);
    let windows = region_windows(siz, region, &outputs, discard_levels)?;
    if width == 0 || height == 0 || windows.iter().any(|window| window.is_empty()) {
        return Err(invalid(
            None,
            None,
            "the region holds no sample of a selected component at the requested resolution",
        ));
    }
    // The tiles whose retained tile-components meet the region's projection
    // on some selected component; no other tile is read. A request without a
    // region reads every tile, so damage anywhere fails closed.
    let mut needed = Vec::new();
    for tile in tiles.tiles {
        let meets = tile_meets_region(siz, tile.rect, &outputs, &windows, discard_levels)?;
        if meets || request.region.is_none() {
            needed
                .try_reserve(1)
                .map_err(|_| CodestreamError::allocation_failed())?;
            needed.push(*tile);
        }
    }
    let selections = tiles.select(&needed, &selected)?;
    Ok(ResolvedRequest {
        selected,
        region,
        width,
        height,
        outputs,
        windows,
        needed,
        selections,
    })
}

/// The projection of `region` onto each component of `outputs` at
/// `discard_levels`.
fn region_windows(
    siz: &SizMarker,
    region: ReferenceGridRect,
    outputs: &[u16],
    discard_levels: u8,
) -> Result<Vec<ReducedWindow>> {
    let mut windows = Vec::new();
    windows
        .try_reserve_exact(outputs.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for index in outputs {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        windows.push(ReducedWindow::new(
            region,
            component.horizontal_separation,
            component.vertical_separation,
            discard_levels,
        )?);
    }
    Ok(windows)
}

/// Whether `tile` holds, at `discard_levels`, a sample of some component of
/// `outputs` inside that component's projection in `windows`.
fn tile_meets_region(
    siz: &SizMarker,
    tile: TileRect,
    outputs: &[u16],
    windows: &[ReducedWindow],
    discard_levels: u8,
) -> Result<bool> {
    let mut meets = false;
    for (index, window) in outputs.iter().zip(windows) {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        meets |= window
            .placement(siz, tile, component, discard_levels)?
            .is_some();
    }
    Ok(meets)
}

/// [`resolve_request`], refusing before any tile is read or any sample
/// storage is allocated a request that would decode more than
/// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`].
///
/// A request on an image with a component above 64 Mi samples counts the
/// window's size on the reference grid for every component it reconstructs,
/// as the selective routes that this path replaced counted every request.
/// One on any other image counts each component's samples on its own grid.
fn resolve_bounded_request(
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
) -> Result<ResolvedRequest> {
    let siz = &codestream.siz;
    let resolved = resolve_request(codestream, tiles, request)?;
    let any_component_transform = !request.before_component_transform
        && resolved.needed.iter().any(|tile| tile.component_transform);
    let mut coded = decode_set(&resolved.selected, any_component_transform);
    // A tile with a Part 2 component transform reconstructs codestream
    // components, in `f64` where they are irreversible, and holds its output
    // beside them.
    let transformed = match tiles.transforms {
        Some(transforms)
            if resolved
                .needed
                .iter()
                .any(|tile| tile.array_transform.is_some()) =>
        {
            // Another tile may hold the selected components untransformed.
            if resolved
                .needed
                .iter()
                .all(|tile| tile.array_transform.is_some())
            {
                coded.clear();
            }
            coded.extend(resolved.selections.coded());
            coded.sort_unstable();
            coded.dedup();
            component_stages::check_operations(
                codestream,
                transforms,
                &resolved,
                request.discard_levels,
            )?;
            true
        }
        _ => false,
    };
    let reference_grid = !general_part1_components_are_bounded(siz);
    let mut aggregate = weighted_decode_samples(siz, &coded, |component| {
        let (width, height) = if reference_grid {
            (resolved.width, resolved.height)
        } else {
            ReducedWindow::new(
                resolved.region,
                component.horizontal_separation,
                component.vertical_separation,
                request.discard_levels,
            )?
            .dimensions()?
        };
        width
            .checked_mul(height)
            .ok_or(CodestreamError::SizeOverflow)
    })?;
    if transformed {
        aggregate =
            resolved
                .windows
                .iter()
                .try_fold(aggregate.saturating_mul(2), |samples, window| {
                    let (width, height) = window.dimensions()?;
                    Ok::<_, CodestreamError>(samples.saturating_add(width.saturating_mul(height)))
                })?;
    }
    if aggregate > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::PacketDecode,
            "the general Part 1 path is bounded to 256 Mi decoded samples per request",
        ));
    }
    Ok(resolved)
}

fn decode_admitted(
    input: &[u8],
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
    payloads: TilePayloads<'_>,
    stop: &Stop<'_>,
    threads: usize,
) -> Result<DecodedImage> {
    decode_admitted_with_work(
        input,
        codestream,
        tiles,
        request,
        payloads,
        stop,
        threads,
        TileReuse::default(),
    )
    .map(|(image, _)| image)
}

#[allow(clippy::too_many_arguments)]
fn decode_admitted_with_work(
    input: &[u8],
    codestream: &Codestream,
    tiles: AdmittedTiles<'_>,
    request: GeneralPart1Request<'_>,
    payloads: TilePayloads<'_>,
    stop: &Stop<'_>,
    threads: usize,
    reuse: TileReuse<'_>,
) -> Result<(DecodedImage, GeneralPart1Work)> {
    let siz = tiles.image_siz(codestream);
    let discard_levels = request.discard_levels;
    let ResolvedRequest {
        selected,
        region,
        width,
        height,
        outputs,
        windows,
        needed,
        selections,
    } = resolve_bounded_request(codestream, tiles, request)?;

    // The only tile of a request usually returns whole planes, which become
    // the output themselves. Its planes are therefore not allocated beside
    // the tile's coefficients, only when a part of one has to be stitched.
    let single_tile = needed.len() == 1;
    let mut planes = Vec::new();
    planes
        .try_reserve_exact(outputs.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    // Each plane's row stride in samples and its length in bytes.
    let mut extents = Vec::new();
    extents
        .try_reserve_exact(outputs.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for (index, window) in outputs.iter().zip(&windows) {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        let (width, height) = window.dimensions()?;
        let len = usize::try_from(
            width
                .checked_mul(height)
                .ok_or(CodestreamError::SizeOverflow)?,
        )
        .ok()
        .and_then(|samples| samples.checked_mul(sample_bytes(component)))
        .ok_or(CodestreamError::SizeOverflow)?;
        planes.push(if single_tile {
            Vec::new()
        } else {
            zeroed_plane(len)?
        });
        let stride = usize::try_from(width).map_err(|_| CodestreamError::SizeOverflow)?;
        extents.push((stride, len));
    }

    let mut work = GeneralPart1Work::default();
    let stitch = |tile: GeneralPart1Tile,
                  (mut tile_samples, tile_work): TileSamples|
     -> Result<()> {
        work.add(&tile_work);
        for (slot, (((index, plane), (stride, len)), window)) in outputs
            .iter()
            .zip(&mut planes)
            .zip(&extents)
            .zip(&windows)
            .enumerate()
        {
            let component = siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let samples = component_position(&tile_samples, slot, *index)
                .and_then(|position| tile_samples.get_mut(position))
                .map(|(_, samples)| samples)
                .ok_or(CodestreamError::SizeOverflow)?;
            let Some(placement) = window.placement(siz, tile.rect, component, discard_levels)?
            else {
                if !samples.is_empty() {
                    return Err(CodestreamError::SizeOverflow);
                }
                continue;
            };
            if single_tile {
                // As wide as the plane and as long: the samples are the
                // plane, packed alike.
                if usize::try_from(placement.width) == Ok(*stride) && samples.len() == *len {
                    *plane = core::mem::take(samples);
                    continue;
                }
                *plane = zeroed_plane(*len)?;
            }
            stitch_tile_sample_plane(plane, *stride, sample_bytes(component), placement, samples)?;
        }
        Ok(())
    };
    let tile_decode = TileDecode {
        input,
        codestream,
        payloads,
        transforms: tiles.transforms,
        points: tiles.points,
        offsets: tiles.offsets,
        quantisers: tiles.quantisers,
        masks: tiles.masks,
        stop,
        selections: &selections,
        selected: &outputs,
        request,
        region,
        reuse,
    };
    tile_decode.run(&needed, threads, stitch)?;

    for (plane, (_, len)) in planes.iter_mut().zip(&extents) {
        if plane.len() != *len {
            // The only tile holds no sample of this component's window.
            *plane = zeroed_plane(*len)?;
        }
    }
    let mut planes: Vec<Option<Vec<u8>>> = planes.into_iter().map(Some).collect();
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(selected.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    // How often the request still names each component.
    let mut wanted = Vec::new();
    wanted
        .try_reserve_exact(outputs.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    wanted.resize(outputs.len(), 0_usize);
    for index in &selected {
        let slot = outputs
            .binary_search(index)
            .map_err(|_| CodestreamError::SizeOverflow)?;
        wanted[slot] += 1;
    }
    for index in &selected {
        let slot = outputs
            .binary_search(index)
            .map_err(|_| CodestreamError::SizeOverflow)?;
        wanted[slot] -= 1;
        let plane = if wanted[slot] > 0 {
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
    Ok((
        DecodedImage {
            width: u32::try_from(width).map_err(|_| CodestreamError::SizeOverflow)?,
            height: u32::try_from(height).map_err(|_| CodestreamError::SizeOverflow)?,
            bits_per_sample: first.bits_per_sample,
            signed: first.signed,
            components: decoded,
        },
        work,
    ))
}

/// Where `samples`, which a tile returns in the order of their components,
/// hold component `index`: at `slot` where they are those of the request, which
/// may be many.
fn component_position(samples: &[(u16, Vec<u8>)], slot: usize, index: u16) -> Option<usize> {
    if samples.get(slot).is_some_and(|(held, _)| *held == index) {
        return Some(slot);
    }
    samples.binary_search_by_key(&index, |(held, _)| *held).ok()
}

/// An output plane of `len` zero bytes.
fn zeroed_plane(len: usize) -> Result<Vec<u8>> {
    let mut plane = Vec::new();
    plane
        .try_reserve_exact(len)
        .map_err(|_| CodestreamError::allocation_failed())?;
    plane.resize(len, 0);
    Ok(plane)
}

/// The rows of a [`GeneralPart1Target`], checked against a resolved request
/// before any tile is decoded.
enum TargetRows<'a, 'b> {
    Planes(&'a mut [GeneralPart1PlaneMut<'b>]),
    Interleaved {
        plane: GeneralPart1PlaneMut<'b>,
        /// Bytes per pixel: one packed sample of each selected component.
        pixel_bytes: usize,
    },
}

/// One tile-component's samples and where they go in its window.
struct TileRows<'s> {
    /// The distinct selected component, as its slot in the request's
    /// outputs.
    slot: usize,
    placement: TileRect,
    samples: &'s [u8],
}

impl<'a, 'b> TargetRows<'a, 'b> {
    /// `target`'s rows when they hold exactly the output the owned decode of
    /// `resolved` describes, or `None`.
    fn new(
        siz: &SizMarker,
        resolved: &ResolvedRequest,
        target: GeneralPart1Target<'a, 'b>,
    ) -> Result<Option<Self>> {
        let first = resolved
            .selected
            .first()
            .and_then(|index| siz.components.get(usize::from(*index)))
            .ok_or(CodestreamError::SizeOverflow)?;
        if u64::from(target.width) != resolved.width
            || u64::from(target.height) != resolved.height
            || target.bits_per_sample != first.bits_per_sample
            || target.signed != first.signed
        {
            return Ok(None);
        }
        // Each selected position's window dimensions and packed sample size.
        let mut layout = Vec::new();
        layout
            .try_reserve_exact(resolved.selected.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        for index in &resolved.selected {
            let slot = resolved
                .outputs
                .binary_search(index)
                .map_err(|_| CodestreamError::SizeOverflow)?;
            let window = resolved
                .windows
                .get(slot)
                .ok_or(CodestreamError::SizeOverflow)?;
            let component = siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let (width, height) = window.dimensions()?;
            layout.push((width, height, sample_bytes(component)));
        }
        let fits = |plane: &GeneralPart1PlaneMut<'_>, (width, height, unit): (u64, u64, usize)| {
            u64::from(plane.width) == width
                && u64::from(plane.height) == height
                && plane_holds(plane, unit)
        };
        match target.rows {
            GeneralPart1Rows::Planes(planes) => {
                let matches = planes.len() == layout.len()
                    && planes
                        .iter()
                        .zip(&layout)
                        .all(|(plane, shape)| fits(plane, *shape));
                Ok(matches.then_some(Self::Planes(planes)))
            }
            GeneralPart1Rows::Interleaved(plane) => {
                let (_, _, sample) = layout[0];
                let Some(pixel_bytes) = sample.checked_mul(layout.len()) else {
                    return Ok(None);
                };
                let matches = layout.iter().all(|(width, height, unit)| {
                    *unit == sample && fits(&plane, (*width, *height, sample))
                }) && plane_holds(&plane, pixel_bytes);
                Ok(matches.then_some(Self::Interleaved { plane, pixel_bytes }))
            }
        }
    }

    /// Write every tile's samples of `decoded`, which holds each needed tile
    /// of `resolved` once. Every tile's samples are checked against their
    /// placement before the first write, so a sample that does not fit its
    /// window fails the decode without writing.
    fn write(
        self,
        siz: &SizMarker,
        resolved: &ResolvedRequest,
        discard_levels: u8,
        decoded: &[(GeneralPart1Tile, Vec<(u16, Vec<u8>)>)],
    ) -> Result<()> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(decoded.len().saturating_mul(resolved.outputs.len()))
            .map_err(|_| CodestreamError::allocation_failed())?;
        for (tile, tile_samples) in decoded {
            for (slot, (index, window)) in
                resolved.outputs.iter().zip(&resolved.windows).enumerate()
            {
                let component = siz
                    .components
                    .get(usize::from(*index))
                    .ok_or(CodestreamError::SizeOverflow)?;
                let samples = component_position(tile_samples, slot, *index)
                    .and_then(|position| tile_samples.get(position))
                    .map(|(_, samples)| samples.as_slice())
                    .ok_or(CodestreamError::SizeOverflow)?;
                let Some(placement) =
                    window.placement(siz, tile.rect, component, discard_levels)?
                else {
                    if !samples.is_empty() {
                        return Err(CodestreamError::SizeOverflow);
                    }
                    continue;
                };
                let (width, height) = window.dimensions()?;
                let expected = u64::from(placement.width)
                    .checked_mul(u64::from(placement.height))
                    .and_then(|count| count.checked_mul(sample_bytes(component) as u64));
                if u64::from(placement.x) + u64::from(placement.width) > width
                    || u64::from(placement.y) + u64::from(placement.height) > height
                    || expected != Some(samples.len() as u64)
                {
                    return Err(CodestreamError::SizeOverflow);
                }
                rows.push(TileRows {
                    slot,
                    placement,
                    samples,
                });
            }
        }
        // Where the request names each component, by component.
        let mut positions = Vec::new();
        positions
            .try_reserve_exact(resolved.selected.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        positions.extend(
            resolved
                .selected
                .iter()
                .enumerate()
                .map(|(at, index)| (*index, at)),
        );
        positions.sort_unstable();
        let mut target = self;
        for tile_rows in &rows {
            let index = resolved.outputs[tile_rows.slot];
            let component = siz
                .components
                .get(usize::from(index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let sample = sample_bytes(component);
            let first = positions.partition_point(|(named, _)| *named < index);
            let named = positions[first..]
                .iter()
                .take_while(|(named, _)| *named == index);
            for &(_, position) in named {
                match &mut target {
                    Self::Planes(planes) => {
                        let plane = planes
                            .get_mut(position)
                            .ok_or(CodestreamError::SizeOverflow)?;
                        write_tile_rows(plane, sample, 0, sample, tile_rows)?;
                    }
                    Self::Interleaved { plane, pixel_bytes } => {
                        let offset = position
                            .checked_mul(sample)
                            .ok_or(CodestreamError::SizeOverflow)?;
                        write_tile_rows(plane, *pixel_bytes, offset, sample, tile_rows)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Whether `plane` has room for `plane.height` rows of `plane.width` units
/// of `unit` bytes at its stride.
fn plane_holds(plane: &GeneralPart1PlaneMut<'_>, unit: usize) -> bool {
    let (Ok(width), Ok(height)) = (usize::try_from(plane.width), usize::try_from(plane.height))
    else {
        return false;
    };
    let Some(row) = width.checked_mul(unit) else {
        return false;
    };
    plane.stride_bytes >= row
        && height
            .checked_sub(1)
            .map_or(Some(0), |rows| {
                rows.checked_mul(plane.stride_bytes)
                    .and_then(|start| start.checked_add(row))
            })
            .is_some_and(|needed| needed <= plane.samples.len())
}

/// Write one tile-component's rows into `plane`, whose pixels are
/// `pixel_bytes` wide, at byte `offset` within each pixel; `sample` is the
/// packed sample size. Planar rows copy whole; interleaved rows scatter
/// sample by sample.
fn write_tile_rows(
    plane: &mut GeneralPart1PlaneMut<'_>,
    pixel_bytes: usize,
    offset: usize,
    sample: usize,
    rows: &TileRows<'_>,
) -> Result<()> {
    let to_usize = |value: u32| usize::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
    let x = to_usize(rows.placement.x)?;
    let y = to_usize(rows.placement.y)?;
    let width = to_usize(rows.placement.width)?;
    let row_bytes = width
        .checked_mul(sample)
        .ok_or(CodestreamError::SizeOverflow)?;
    if row_bytes == 0 {
        return Ok(());
    }
    let span = width
        .checked_sub(1)
        .and_then(|pixels| pixels.checked_mul(pixel_bytes))
        .and_then(|start| start.checked_add(sample))
        .ok_or(CodestreamError::SizeOverflow)?;
    for (row, source) in rows.samples.chunks_exact(row_bytes).enumerate() {
        let start = y
            .checked_add(row)
            .and_then(|line| line.checked_mul(plane.stride_bytes))
            .and_then(|line| {
                x.checked_mul(pixel_bytes)
                    .and_then(|column| line.checked_add(column))
            })
            .and_then(|start| start.checked_add(offset))
            .ok_or(CodestreamError::SizeOverflow)?;
        let target = start
            .checked_add(span)
            .and_then(|end| plane.samples.get_mut(start..end))
            .ok_or(CodestreamError::SizeOverflow)?;
        if pixel_bytes == sample {
            target.copy_from_slice(source);
        } else {
            for (pixel, value) in target
                .chunks_mut(pixel_bytes)
                .zip(source.chunks_exact(sample))
            {
                pixel[..sample].copy_from_slice(value);
            }
        }
    }
    Ok(())
}

/// Decomposition levels Part 1 allows in COD and COC (A.6.1, Table A.15).
const MAX_DECOMPOSITION_LEVELS: u8 = 32;

fn reduction_beyond_decomposition_levels() -> CodestreamError {
    general_unsupported(
        Some(Marker::Cod),
        UnsupportedConstruct::Transform,
        "a reduction beyond a tile-component's decomposition levels is not defined",
    )
}

/// One reference-grid span `[origin, end)` divided by `separation` and then
/// by `2^discard_levels`, each with ceiling (B-2, B-14). Successive ceiling
/// divisions by positive integers equal one ceiling division by their
/// product, so the span is divided once.
fn reduced_span(origin: u64, end: u64, separation: u8, discard_levels: u8) -> Result<(u64, u64)> {
    if separation == 0 || discard_levels > MAX_DECOMPOSITION_LEVELS {
        return Err(CodestreamError::SizeOverflow);
    }
    let divisor = u64::from(separation) << discard_levels;
    Ok((origin.div_ceil(divisor), end.div_ceil(divisor)))
}

/// The region a request decodes: the image area when it names none.
fn request_region(siz: &SizMarker, region: Option<ReferenceGridRect>) -> Result<ReferenceGridRect> {
    let image = siz.image_reference_rect()?;
    match region {
        None => Ok(image),
        Some(region) if image.intersection(region) == Some(region) => Ok(region),
        Some(_) => Err(invalid(
            None,
            None,
            "the decode region must lie inside the image area",
        )),
    }
}

/// A region projected onto one component grid at the requested resolution:
/// absolute half-open spans, each edge divided by the separation times
/// `2^discard_levels` with ceiling (B-2, B-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReducedWindow {
    x0: u64,
    x1: u64,
    y0: u64,
    y1: u64,
}

impl ReducedWindow {
    fn new(
        region: ReferenceGridRect,
        horizontal_separation: u8,
        vertical_separation: u8,
        discard_levels: u8,
    ) -> Result<Self> {
        let (x0, x1) = reduced_span(
            u64::from(region.x0()),
            u64::from(region.x1()),
            horizontal_separation,
            discard_levels,
        )?;
        let (y0, y1) = reduced_span(
            u64::from(region.y0()),
            u64::from(region.y1()),
            vertical_separation,
            discard_levels,
        )?;
        Ok(Self { x0, x1, y0, y1 })
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn dimensions(self) -> Result<(u64, u64)> {
        Ok((
            self.x1.saturating_sub(self.x0),
            self.y1.saturating_sub(self.y0),
        ))
    }

    /// The part of `bounds` inside the window, or `None` when they do not
    /// meet.
    fn clip(self, bounds: Part1GridRect) -> Option<Part1GridRect> {
        let clipped = Part1GridRect {
            x0: self.x0.max(bounds.x0),
            y0: self.y0.max(bounds.y0),
            x1: self.x1.min(bounds.x1),
            y1: self.y1.min(bounds.y1),
        };
        (!clipped.is_empty()).then_some(clipped)
    }

    /// Where the part of a tile-component inside the window lands in the
    /// window's plane, or `None` when the tile-component has no sample in
    /// the window at the requested resolution. The tile-component's
    /// retained bounds are its reference-grid bounds divided as the window's
    /// are (B-12, B-14).
    fn placement(
        self,
        siz: &SizMarker,
        tile: TileRect,
        component: &ComponentParameters,
        discard_levels: u8,
    ) -> Result<Option<TileRect>> {
        let x = u64::from(siz.image_origin_x) + u64::from(tile.x);
        let y = u64::from(siz.image_origin_y) + u64::from(tile.y);
        let (x0, x1) = reduced_span(
            x,
            x + u64::from(tile.width),
            component.horizontal_separation,
            discard_levels,
        )?;
        let (y0, y1) = reduced_span(
            y,
            y + u64::from(tile.height),
            component.vertical_separation,
            discard_levels,
        )?;
        let Some(clipped) = self.clip(Part1GridRect { x0, y0, x1, y1 }) else {
            return Ok(None);
        };
        let narrow = |value: u64| u32::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
        Ok(Some(TileRect {
            x: narrow(clipped.x0 - self.x0)?,
            y: narrow(clipped.y0 - self.y0)?,
            width: narrow(clipped.width())?,
            height: narrow(clipped.height())?,
            ..tile
        }))
    }
}

/// Where a tile-component lands in its image-component plane reduced by
/// `discard_levels`, or `None` when it holds no samples there. Equation B-12
/// leaves a tile-component of a non-empty image-component empty when the
/// tile spans no multiple of the component's separation in some direction;
/// it then has no precincts at any resolution (B-16), so it has no packets
/// (B.6) and contributes nothing to the plane. A reduction can likewise leave
/// a non-empty tile-component with no samples at the retained resolution
/// (B-14).
#[cfg(feature = "std")]
fn tile_component_placement(
    codestream: &Codestream,
    tile: TileRect,
    component: &ComponentParameters,
    discard_levels: u8,
) -> Result<Option<TileRect>> {
    let siz = &codestream.siz;
    let axis = |image_origin: u32, offset: u32, length: u32, separation: u8| {
        let start = u64::from(image_origin) + u64::from(offset);
        let (plane_origin, _) = reduced_span(
            u64::from(image_origin),
            u64::from(image_origin),
            separation,
            discard_levels,
        )?;
        let (start, end) =
            reduced_span(start, start + u64::from(length), separation, discard_levels)?;
        let offset = start
            .checked_sub(plane_origin)
            .ok_or(CodestreamError::SizeOverflow)?;
        Ok::<_, CodestreamError>((
            u32::try_from(offset).map_err(|_| CodestreamError::SizeOverflow)?,
            u32::try_from(end.saturating_sub(start)).map_err(|_| CodestreamError::SizeOverflow)?,
        ))
    };
    let (x, width) = axis(
        siz.image_origin_x,
        tile.x,
        tile.width,
        component.horizontal_separation,
    )?;
    let (y, height) = axis(
        siz.image_origin_y,
        tile.y,
        tile.height,
        component.vertical_separation,
    )?;
    if width == 0 || height == 0 {
        return Ok(None);
    }
    Ok(Some(TileRect {
        x,
        y,
        width,
        height,
        ..tile
    }))
}

/// Packed bytes per sample in the output planes.
fn sample_bytes(component: &ComponentParameters) -> usize {
    usize::from(component.bits_per_sample.div_ceil(8))
}

/// What every tile of one request shares, so that tiles can be decoded on
/// several threads.
#[derive(Clone, Copy)]
struct TileDecode<'a> {
    input: &'a [u8],
    codestream: &'a Codestream,
    payloads: TilePayloads<'a>,
    transforms: Option<&'a ComponentTransforms>,
    points: Option<&'a PointTransforms>,
    offsets: Option<&'a DcOffsets>,
    quantisers: Option<&'a Quantisers>,
    masks: Option<&'a VisualMasks>,
    selections: &'a Selections,
    stop: &'a Stop<'a>,
    /// The components of the request, sorted and each once.
    selected: &'a [u16],
    request: GeneralPart1Request<'a>,
    region: ReferenceGridRect,
    reuse: TileReuse<'a>,
}

/// What a request's tiles keep between requests: tile plans in `plans`,
/// and coefficient planes and thread workspaces in `storage`. They differ
/// when a caller's [`GeneralPart1Storage`] replaces a source's own storage.
#[derive(Clone, Copy, Default)]
struct TileReuse<'a> {
    plans: Option<&'a SourceReuse>,
    storage: Option<&'a SourceReuse>,
}

/// One tile's samples, in the order of their components, and the work of
/// decoding them.
type TileSamples = (Vec<(u16, Vec<u8>)>, GeneralPart1Work);

impl TileDecode<'_> {
    /// Decode `tiles` and hand each tile's samples to `stitch`, on up to
    /// `threads` threads. Tile workers take the threads first; a tile
    /// decoded while some are free shares its code-blocks and its large
    /// synthesis levels among them (see [`threads`]). Each tile's samples
    /// are independent of the other tiles (B.3) and every stitch writes its
    /// own tile's samples, so the output does not depend on the thread
    /// count. The error returned is the one the serial decode would return:
    /// that of the first failing tile in `tiles` order.
    ///
    /// Each worker holds one tile's working set at a time, and
    /// [`Self::worker_limit`] holds the whole coefficient planes of the tiles
    /// decoded at once to [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`]; a
    /// tile that holds bands instead holds no more than them. [`TileQueue`]
    /// holds the state of their packets, which each tile keeps while they are
    /// parsed, to the bound of one tile,
    /// `packet_state::MAX_PACKET_STATE_BYTES`. A
    /// tile whose whole planes exceed the bound is decoded with no other, and
    /// holds the bands of one component's window at a time, within
    /// [`MAX_GENERAL_PART1_WINDOW_SAMPLES`]. Beyond that a tile worker adds
    /// only its packet scope, its code-block scratch and the storage of at
    /// most one windowed synthesis, which
    /// [`window_storage_allowance`] bounds by its tile's planes. A thread
    /// sharing a tile's work adds code-block scratch or synthesis lines.
    /// The column pass needs two lines per worker and can grow one into
    /// a strip by less than 2 MiB. Its references to the level's rows
    /// take at most a sixteenth of that level's bytes.
    fn run(
        self,
        tiles: &[GeneralPart1Tile],
        threads: usize,
        stitch: impl FnMut(GeneralPart1Tile, TileSamples) -> Result<()> + Send,
    ) -> Result<()> {
        let threads = Threads::new(threads);
        let result = self.run_on(tiles, &threads, stitch);
        threads.finish();
        result
    }

    fn run_on(
        self,
        tiles: &[GeneralPart1Tile],
        threads: &Threads,
        mut stitch: impl FnMut(GeneralPart1Tile, TileSamples) -> Result<()> + Send,
    ) -> Result<()> {
        let scope = CodestreamPacketScope::new(self.input, self.codestream, None);
        #[cfg(feature = "std")]
        if tiles.len() > 1 {
            let workers = threads.acquire(self.worker_limit(tiles)? - 1);
            if workers > 0 {
                return self.run_threaded(&scope, tiles, threads, workers, stitch);
            }
        }
        for tile in tiles {
            self.stop.check()?;
            stitch(*tile, self.tile(&scope, threads, *tile)?)?;
        }
        Ok(())
    }

    /// The packet state that a decode of `tile` holds.
    #[cfg(feature = "std")]
    fn packet_state(&self, scope: &CodestreamPacketScope<'_>, tile: TileRect) -> u64 {
        #[cfg(test)]
        COUNTED_TILES.with(|tiles| tiles.set(tiles.get() + 1));
        let siz = &self.codestream.siz;
        let structure = scope.effective_headers().and_then(|headers| {
            Ok((
                tile_component_styles(&headers.state, siz.component_count(), tile.tile_index)?,
                TileDecompositions::new(headers.state.decompositions.as_ref(), tile.tile_index),
            ))
        });
        super::packet_state::held_by_tile(siz, tile, structure)
    }

    /// The most of `tiles`, at least one, to decode at once, so that the
    /// whole coefficient planes held at once stay within
    /// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`].
    #[cfg(feature = "std")]
    fn worker_limit(&self, tiles: &[GeneralPart1Tile]) -> Result<usize> {
        let (mut total, mut largest) = (0_u64, 1_u64);
        for tile in tiles {
            let samples = weighted_decode_samples(
                &self.codestream.siz,
                &tile_decode_set(
                    *tile,
                    self.selections,
                    self.selected,
                    self.request.before_component_transform,
                )?,
                |component| {
                    Ok(tile_component_placement(
                        self.codestream,
                        tile.rect,
                        component,
                        self.request.discard_levels,
                    )?
                    .map_or(0, |placement| {
                        u64::from(placement.width) * u64::from(placement.height)
                    }))
                },
            )?;
            // A Part 2 component transform holds its irreversible inputs in
            // `f64`, and visual masking a second plane beside each.
            let doubled =
                u32::from(tile.array_transform.is_some()) + u32::from(self.masks.is_some());
            let samples = samples.saturating_mul(1 << doubled);
            total = total.saturating_add(samples);
            largest = largest.max(samples);
        }
        if total <= MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
            return Ok(tiles.len());
        }
        let limit = MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES / largest;
        Ok(usize::try_from(limit)
            .unwrap_or(usize::MAX)
            .clamp(1, tiles.len()))
    }

    /// Decode `tiles` on the calling thread, which uses `scope`, and
    /// `workers` tile workers, already taken from `threads`.
    #[cfg(feature = "std")]
    fn run_threaded(
        self,
        scope: &CodestreamPacketScope<'_>,
        tiles: &[GeneralPart1Tile],
        threads: &Threads,
        workers: usize,
        stitch: impl FnMut(GeneralPart1Tile, TileSamples) -> Result<()> + Send,
    ) -> Result<()> {
        use std::sync::{Mutex, PoisonError};

        let stitch = Mutex::new(stitch);
        let queue = TileQueue::new(tiles.len(), super::packet_state::MAX_PACKET_STATE_BYTES);
        // Each worker counts the packet state of the tiles that it takes, so
        // that the count is shared as the tiles are and ends where they do. A
        // tile whose plan a source has kept parses no packets, but counts all
        // the same.
        let decode = |packets: &CodestreamPacketScope<'_>, position: usize| {
            self.stop.check()?;
            let tile = tiles[position];
            let Some(held) = queue.hold(position, self.packet_state(packets, tile.rect)) else {
                return Ok(false);
            };
            let samples = self.tile(packets, threads, tile)?;
            drop(held);
            (stitch.lock().unwrap_or_else(PoisonError::into_inner))(tile, samples)?;
            Ok(true)
        };
        let work = |packets: &CodestreamPacketScope<'_>| {
            while let Some(position) = queue.take() {
                match decode(packets, position) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => queue.fail(position, error),
                }
            }
        };
        let work_alone = || {
            work(&CodestreamPacketScope::new(
                self.input,
                self.codestream,
                None,
            ))
        };
        std::thread::scope(|threads_scope| {
            // The calling thread is one of the workers. A thread the
            // operating system refuses only lowers the parallelism: no
            // further thread is requested and the workers already running,
            // with the calling thread, take every tile. A worker that finds
            // no tile left, or whose tile went back, returns its thread at
            // once, so that the workers still decoding may share their tiles'
            // work on it.
            for started in 0..workers {
                if !threads.spawn_returning(threads_scope, work_alone) {
                    threads.release(workers - started);
                    break;
                }
            }
            work(scope);
            threads.release_caller();
        });
        queue.finish()
    }

    fn tile(
        &self,
        scope: &CodestreamPacketScope<'_>,
        threads: &Threads,
        tile: GeneralPart1Tile,
    ) -> Result<TileSamples> {
        let (mut samples, work) = decode_tile(
            scope,
            self.payloads,
            self.transforms,
            self.offsets,
            self.quantisers,
            self.masks,
            self.selections,
            self.stop,
            threads,
            tile,
            self.selected,
            self.request,
            self.region,
            self.reuse,
        )?;
        if let Some(points) = self.points {
            point_stage::apply(
                points,
                tile.rect.tile_index,
                &mut samples,
                threads,
                self.stop,
            )?;
        }
        Ok((samples, work))
    }
}

/// One tile's tile-part payloads read from a positioned source, joined in
/// codestream order.
pub(crate) struct SourceTilePayload {
    bytes: Vec<u8>,
    /// The end of each tile-part's payload in `bytes`.
    ends: Vec<usize>,
}

impl SourceTilePayload {
    /// Read the tile-part payloads of `tile_index`. They must match the
    /// tile's retained tile-parts in `scope`, in number and length.
    pub(crate) fn read(
        scope: &CodestreamPacketScope<'_>,
        source: &dyn source::CodestreamSource,
        spans: &HeaderMap<u16, Vec<SourcePayloadSpan>>,
        tile_index: u16,
    ) -> Result<Self> {
        let spans = spans
            .get(&tile_index)
            .ok_or(CodestreamError::SizeOverflow)?;
        let mut retained = scope.retained_tile_parts(tile_index)?;
        for span in spans {
            if retained.next().map(|tile_part| tile_part.payload_len) != Some(Some(span.len)) {
                return Err(CodestreamError::SizeOverflow);
            }
        }
        if retained.next().is_some() {
            return Err(CodestreamError::SizeOverflow);
        }
        let len = spans
            .iter()
            .try_fold(0_usize, |len, span| len.checked_add(span.len))
            .ok_or(CodestreamError::SizeOverflow)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| CodestreamError::allocation_failed())?;
        bytes.resize(len, 0);
        let mut ends = Vec::new();
        ends.try_reserve_exact(spans.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        let mut start = 0_usize;
        for span in spans {
            let end = start + span.len;
            source.read_exact_at(span.source_offset, &mut bytes[start..end])?;
            ends.push(end);
            start = end;
        }
        Ok(Self { bytes, ends })
    }

    pub(crate) fn payload(&self) -> Result<TilePartPayload<'_>> {
        let mut start = 0;
        let spans = self
            .ends
            .iter()
            .map(|end| {
                let span = TilePayloadSpan {
                    logical_offset: start,
                    bytes: &self.bytes[start..*end],
                };
                start = *end;
                span
            })
            .collect_header()?;
        Ok(TilePartPayload {
            spans,
            len: self.bytes.len(),
        })
    }
}

/// Decode one tile and return the packed samples of each component of
/// `selected`, which is sorted and holds each once, at the requested
/// resolution inside `region`'s projection, in the order
/// [`ReducedWindow::placement`] places them, with the work of decoding them.
/// Each component keeps its own effective coding style,
/// quantisation and Maxshift value. A tile whose plan `reuse` kept
/// for this request's layers and components takes its coding styles,
/// topologies and code-block contributions from that plan; it still reads
/// the tile's whole payload, as a decode without the plan does, and decodes
/// from those bytes. Any other tile parses its packets and, given `reuse`'s
/// plans, keeps the result as its plan. Planes and thread workspaces come
/// from and return to `reuse`'s storage.
#[allow(clippy::too_many_arguments)]
fn decode_tile(
    scope: &CodestreamPacketScope<'_>,
    payloads: TilePayloads<'_>,
    transforms: Option<&ComponentTransforms>,
    offsets: Option<&DcOffsets>,
    quantisers: Option<&Quantisers>,
    masks: Option<&VisualMasks>,
    selections: &Selections,
    stop: &Stop<'_>,
    threads: &Threads,
    tile: GeneralPart1Tile,
    selected: &[u16],
    request: GeneralPart1Request<'_>,
    region: ReferenceGridRect,
    reuse: TileReuse<'_>,
) -> Result<TileSamples> {
    let TileReuse {
        plans,
        storage: reuse,
    } = reuse;
    let siz = &scope.codestream.siz;
    let component_transform = tile.component_transform && !request.before_component_transform;
    let array_transform = match (transforms, tile.array_transform) {
        (Some(transforms), Some(plan)) => Some(component_stages::TileTransform::new(
            transforms, selections, plan,
        )?),
        (None, None) | (Some(_), None) => None,
        (None, Some(_)) => return Err(foreign_admission()),
    };
    let decode_set = match array_transform {
        Some(transform) => transform.selection.coded().to_vec(),
        None => decode_set(selected, component_transform),
    };
    let key = plans.map(|_| PlanKey {
        tile: tile.rect.tile_index,
        max_layers: request.max_layers,
        decode_set: decode_set.clone(),
    });
    let kept = plans
        .zip(key.as_ref())
        .and_then(|(plans, key)| plans.plan(key));
    let header = match &kept {
        Some(_) => None,
        None => Some((
            tile_component_styles(
                &scope.effective_headers()?.state,
                siz.component_count(),
                tile.rect.tile_index,
            )?,
            scope,
        )),
    };
    // A planned decode may be handed another codestream's admission; the
    // component transform it recorded must still be this tile's.
    let first_transform = match (&kept, &header) {
        (Some(plan), _) => plan.component_transform,
        (None, Some((component_styles, _))) => component_styles
            .first()
            .map(|style| applies_component_transform(siz, style)),
        (None, None) => None,
    };
    if first_transform != Some(tile.component_transform) {
        return Err(foreign_admission());
    }
    let maxshifts = match &header {
        Some((_, scope)) => Some(scope.general_part1_maxshifts()?),
        None => None,
    };
    #[cfg(test)]
    DECODED_TILES.with(|tiles| tiles.set(tiles.get() + 1));
    #[cfg(test)]
    DECODED_TILE_INDICES.with(|indices| indices.borrow_mut().push(tile.rect.tile_index));
    let mut topologies = Vec::new();
    let mut styles = Vec::new();
    let mut shifts = Vec::new();
    let mut windows = Vec::new();
    windows
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    if kept.is_none() {
        topologies
            .try_reserve_exact(decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        styles
            .try_reserve_exact(decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        shifts
            .try_reserve_exact(decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
    }
    let mut decompositions = TileDecompositions::new(
        match &header {
            Some((_, scope)) => scope.effective_headers()?.state.decompositions.as_ref(),
            None => None,
        },
        tile.rect.tile_index,
    );
    let mut own_kernels = Vec::new();
    if let Some((_, scope)) = &header {
        own_kernels = tile_kernels(
            scope.effective_headers()?.state.kernels.as_ref(),
            tile.rect.tile_index,
            &decode_set,
        )?;
    }
    let kernels = kept.as_ref().map_or(&own_kernels, |plan| &plan.kernels);
    let mut masks_of_slots = Vec::new();
    masks_of_slots
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for (slot, index) in decode_set.iter().enumerate() {
        let style = *match (&kept, &header) {
            (Some(plan), _) => plan.styles.get(slot),
            (None, Some((component_styles, _))) => component_styles.get(usize::from(*index)),
            (None, None) => None,
        }
        .ok_or(CodestreamError::SizeOverflow)?;
        if style.decomposition_levels < request.discard_levels {
            return Err(reduction_beyond_decomposition_levels());
        }
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        let mut built = None;
        let topology = match &kept {
            Some(plan) => plan
                .topologies
                .get(slot)
                .ok_or(CodestreamError::SizeOverflow)?,
            None => built.insert(Part1PrecinctTopology::with_decomposition(
                siz,
                tile.rect,
                *index,
                style,
                decompositions.get(*index)?,
            )?),
        };
        if topology
            .decomposition
            .as_ref()
            .is_some_and(|decomposition| decomposition.reducible_levels() < request.discard_levels)
        {
            return Err(general_unsupported(
                Some(Marker::Cod),
                UnsupportedConstruct::Transform,
                "a reduction past a decomposition level that splits one direction scales the two directions unequally",
            ));
        }
        let mask = masks.and_then(|masks| {
            let retained = style.decomposition_levels - request.discard_levels;
            masks.get(tile.rect.tile_index, *index, retained)
        });
        masks_of_slots.push(mask);
        windows.push(SlotWindow::new(
            topology,
            style.transform,
            ReducedWindow::new(
                region,
                component.horizontal_separation,
                component.vertical_separation,
                request.discard_levels,
            )?,
            request.discard_levels,
            // Reversible components above 16 bits keep every code-block:
            // their synthesis is checked against `i32`, and coefficients
            // left at zero must not raise an overflow a complete decode
            // would not. So does an arbitrary decomposition, whose bands these
            // intervals do not describe, a kernel that ATK defines, whose
            // filters may read further, and visual masking across code-blocks,
            // where a coefficient depends on all of those before it.
            mask.is_none_or(|mask| mask.respect_block_boundaries)
                && topology.decomposition.is_none()
                && !matches!(kernels.get(slot), Some(Some(_)))
                && !(style.transform == WaveletTransform::Reversible53
                    && component.bits_per_sample > MAX_NARROW_PRECISION),
        )?);
        if let Some(topology) = built {
            topologies.push(topology);
            styles.push(style);
            shifts.push(
                maxshifts
                    .as_ref()
                    .and_then(|maxshifts| maxshifts.shift(tile.rect.tile_index, *index)),
            );
        }
    }

    let source_payload;
    let payload = match payloads {
        TilePayloads::Input => scope.tile_payload_spans(tile.rect)?,
        TilePayloads::Source { source, spans } => {
            source_payload = SourceTilePayload::read(scope, source, spans, tile.rect.tile_index)?;
            source_payload.payload()?
        }
    };
    let plan = match kept {
        Some(plan) => plan,
        None => {
            // Components may have different decomposition levels, so no
            // resolution bound applies across the tile.
            let parsed = parse_default_precinct_packets_in_scope(
                scope,
                tile.rect,
                &payload,
                request.max_layers,
                None,
                Some(&decode_set),
                PacketOrganisationConfig::GENERAL_PART1,
                HtCodingSetRetention::Complete,
            )?;
            #[cfg(test)]
            PARSED_PACKETS.with(|packets| packets.set(packets.get() + parsed.packet_count));
            let plan = Arc::new(TilePlan {
                component_transform: first_transform,
                styles,
                kernels: core::mem::take(&mut own_kernels),
                shifts,
                topologies,
                contributions: parsed.contributions,
                undecided_mixed: parsed.undecided_mixed,
                quantisers: parsed.quantisers,
                bypass_bitplane: scope
                    .effective_headers()?
                    .state
                    .bypass_starts
                    .as_ref()
                    .map_or(PART1_BYPASS_BITPLANE, |starts| {
                        starts.get(tile.rect.tile_index)
                    }),
            });
            if let Some((plans, key)) = plans.zip(key) {
                plans.keep_plan(key, Arc::clone(&plan));
            }
            plan
        }
    };
    let styles = &plan.styles;
    let geometry = ComponentGeometry {
        decode_set: &decode_set,
        topologies: &plan.topologies,
        styles,
        kernels: &plan.kernels,
        shifts: &plan.shifts,
        windows: &windows,
        discard_levels: request.discard_levels,
        stop,
        undecided_mixed: &plan.undecided_mixed,
        bypass_bitplane: plan.bypass_bitplane,
        block_quantisers: &plan.quantisers,
        headers: &scope.effective_headers()?.state,
        tile: tile.rect.tile_index,
        quantisers,
        masks: &masks_of_slots,
        reuse,
    };
    let offset = |component| offsets.and_then(|all| all.get(tile.rect.tile_index, component));
    // A tile whose irreversible components include one above 16 bits
    // reconstructs all of them in `f64`, so that a component transform
    // combines one sample type; `f32` cannot hold their magnitudes exactly.
    // A Part 2 component transform reads only `f64`.
    let wide_irreversible = array_transform.is_some()
        || decode_set.iter().zip(styles).try_fold(
            false,
            |wide, (index, style)| -> Result<bool> {
                let component = siz
                    .components
                    .get(usize::from(*index))
                    .ok_or(CodestreamError::SizeOverflow)?;
                Ok(wide
                    || (style.transform == WaveletTransform::Irreversible97
                        && component.bits_per_sample > MAX_NARROW_PRECISION))
            },
        )?;
    let layout = geometry.layout(siz, wide_irreversible, &plan.contributions)?;
    let mut work = GeneralPart1Work::default();
    // The tile thread's synthesis storage, kept from one tile-component to
    // the next.
    let mut storage = Scratch::new(reuse);
    // The selected reversible components of at most 16 bits outside the
    // component transform, with the DC level shift of Part 1, may be packed as
    // their code-blocks are placed.
    let mut packable = Vec::new();
    packable
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for (slot, (index, style)) in decode_set.iter().zip(styles).enumerate() {
        let component = siz
            .components
            .get(usize::from(*index))
            .ok_or(CodestreamError::SizeOverflow)?;
        packable.push(
            style.transform == WaveletTransform::Reversible53
                && component.bits_per_sample <= MAX_NARROW_PRECISION
                && array_transform.is_none()
                && offset(*index).is_none()
                && selected.binary_search(index).is_ok()
                && !(component_transform && decode_set.starts_with(&[0, 1, 2]) && slot < 3),
        );
    }
    let (mut reversible, mut packed) = reconstruct_reversible(
        &payload,
        siz,
        geometry,
        &layout,
        threads,
        &plan.contributions,
        &packable,
        &mut storage,
        &mut work,
    )?;
    let (mut irreversible, mut wide) = if wide_irreversible {
        (
            empty_planes(decode_set.len())?,
            reconstruct_irreversible::<f64>(
                &payload,
                siz,
                geometry,
                &layout,
                threads,
                &plan.contributions,
                &mut storage,
                &mut work,
            )?,
        )
    } else {
        (
            reconstruct_irreversible::<f32>(
                &payload,
                siz,
                geometry,
                &layout,
                threads,
                &plan.contributions,
                &mut storage,
                &mut work,
            )?,
            empty_planes(decode_set.len())?,
        )
    };
    // Admission holds components 0 to 2 to one wavelet transform under a
    // component transform (G.2, G.3).
    if component_transform && decode_set.starts_with(&[0, 1, 2]) {
        match styles.first().map(|style| style.transform) {
            Some(WaveletTransform::Reversible53) => {
                let [y, db, dr, ..] = reversible.as_mut_slice() else {
                    return Err(CodestreamError::SizeOverflow);
                };
                // Admission holds components 0 to 2 to one precision (G.2), or
                // to at most 16 bits each.
                let wide = siz
                    .components
                    .first()
                    .is_some_and(|component| component.bits_per_sample > MAX_NARROW_PRECISION);
                if wide {
                    inverse_wide_reversible_component_transform(y, db, dr)?;
                } else {
                    inverse_reversible_component_transform(threads, y, db, dr)?;
                }
            }
            Some(WaveletTransform::Irreversible97) => {
                let result = if wide_irreversible {
                    let [y, cb, cr, ..] = wide.as_mut_slice() else {
                        return Err(CodestreamError::SizeOverflow);
                    };
                    f64::inverse_component_transform(y, cb, cr)
                } else {
                    let [y, cb, cr, ..] = irreversible.as_mut_slice() else {
                        return Err(CodestreamError::SizeOverflow);
                    };
                    f32::inverse_component_transform(y, cb, cr)
                };
                result.map_err(|_| {
                    invalid(
                        None,
                        Some(Marker::Cod),
                        "inverse irreversible component transform produced a non-finite sample",
                    )
                })?;
            }
            None => return Err(CodestreamError::SizeOverflow),
        }
    }

    if let Some(transform) = array_transform {
        let mut samples = transform.apply(
            CodedPlanes {
                reversible: &reversible,
                irreversible: &wide,
            },
            |sampling| {
                let window =
                    ReducedWindow::new(region, sampling.0, sampling.1, request.discard_levels)?;
                usize::try_from(component_stages::grid_samples(
                    siz,
                    tile.rect,
                    &window,
                    sampling,
                    request.discard_levels,
                )?)
                .map_err(|_| CodestreamError::SizeOverflow)
            },
            threads,
            stop,
        )?;
        if let Some(reuse) = reuse {
            for plane in reversible.into_iter().rev() {
                reuse.give_plane::<i32>(plane);
            }
            for plane in wide.into_iter().rev() {
                reuse.give_plane::<f64>(plane);
            }
        }
        samples.sort_unstable_by_key(|(index, _)| *index);
        return Ok((samples, work));
    }

    let mut samples = Vec::new();
    samples
        .try_reserve_exact(decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    // Each component's coefficients are released or kept for later requests
    // once its samples are packed, so a tile never holds every packed
    // component beside every coefficient plane. Threads therefore share the
    // samples of one component at a time. The planes allocated last are
    // released first, so the freed storage stays together for the caller's
    // next buffer.
    let release = |reversible, irreversible, wide| {
        if let Some(reuse) = reuse {
            reuse.give_plane::<i32>(reversible);
            reuse.give_plane::<f32>(irreversible);
            reuse.give_plane::<f64>(wide);
        }
    };
    for (((((index, style), reversible), irreversible), wide), packed) in decode_set
        .iter()
        .zip(styles)
        .zip(reversible)
        .zip(irreversible)
        .zip(wide)
        .zip(packed.drain(..))
        .rev()
    {
        if selected.binary_search(index).is_ok() {
            let component = siz
                .components
                .get(usize::from(*index))
                .ok_or(CodestreamError::SizeOverflow)?;
            let packed = match (style.transform, offset(*index)) {
                (WaveletTransform::Reversible53, Some(offset)) => {
                    offset_stage::pack(component, offset, &reversible, threads, stop)?
                }
                (WaveletTransform::Irreversible97, Some(offset)) if wide_irreversible => {
                    offset_stage::pack(component, offset, &wide, threads, stop)?
                }
                (WaveletTransform::Irreversible97, Some(offset)) => {
                    offset_stage::pack(component, offset, &irreversible, threads, stop)?
                }
                (WaveletTransform::Reversible53, None)
                    if component.bits_per_sample > MAX_NARROW_PRECISION =>
                {
                    wide_component_samples_to_bytes(
                        component,
                        reversible.iter().map(|sample| Ok(i64::from(*sample))),
                    )?
                }
                (WaveletTransform::Reversible53, None) => match packed {
                    Some(packed) => packed,
                    None => reversible_component_samples_to_bytes(threads, component, &reversible)?,
                },
                (WaveletTransform::Irreversible97, None) if wide_irreversible => {
                    wide_component_samples_to_bytes(
                        component,
                        wide.iter()
                            .map(|sample| round_ties_even_f64_to_i64(*sample)),
                    )?
                }
                (WaveletTransform::Irreversible97, None) => {
                    irreversible_component_samples_to_bytes(component, &irreversible)?
                }
            };
            samples.push((*index, packed));
        }
        release(reversible, irreversible, wide);
    }
    samples.reverse();
    Ok((samples, work))
}

/// `len` zero bytes for the packed samples of a component.
fn zeroed_samples(len: usize) -> Result<Vec<u8>> {
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(len)
        .map_err(|_| CodestreamError::allocation_failed())?;
    samples.resize(len, 0);
    Ok(samples)
}

/// Pack one component's reversible samples of at most 16 bits, in runs of
/// samples shared among `threads`.
fn reversible_component_samples_to_bytes(
    threads: &Threads,
    component: &ComponentParameters,
    coefficients: &[i32],
) -> Result<Vec<u8>> {
    let sample_bytes = sample_bytes(component);
    let len = coefficients
        .len()
        .checked_mul(sample_bytes)
        .ok_or(CodestreamError::SizeOverflow)?;
    let mut samples = zeroed_samples(len)?;
    let wanted = threads.for_samples(coefficients.len());
    let run = coefficients.len().div_ceil(wanted).max(1);
    threads.for_each_part(
        wanted,
        coefficients
            .chunks(run)
            .zip(samples.chunks_mut(run * sample_bytes)),
        |(coefficients, samples)| {
            write_component_samples(
                component.bits_per_sample,
                component.signed,
                coefficients,
                samples,
            )
        },
    )?;
    Ok(samples)
}

/// Packed samples of `samples` zero coefficients of a component of at most
/// 16 bits, set in runs of samples shared among `threads`.
fn zero_component_samples(
    threads: &Threads,
    component: &ComponentParameters,
    samples: usize,
) -> Result<Vec<u8>> {
    let sample_bytes = sample_bytes(component);
    let len = samples
        .checked_mul(sample_bytes)
        .ok_or(CodestreamError::SizeOverflow)?;
    let mut zero = [0_u8; 2];
    write_component_samples(
        component.bits_per_sample,
        component.signed,
        &[0],
        zero.get_mut(..sample_bytes)
            .ok_or(CodestreamError::SizeOverflow)?,
    )?;
    let mut packed = zeroed_samples(len)?;
    if zero != [0, 0] {
        let wanted = threads.for_samples(samples);
        let run = samples.div_ceil(wanted).max(1) * sample_bytes;
        threads.for_each_part(wanted, packed.chunks_mut(run), |part| {
            match sample_bytes {
                1 => part.fill(zero[0]),
                _ => part.as_chunks_mut::<2>().0.fill(zero),
            }
            Ok::<_, CodestreamError>(())
        })?;
    }
    Ok(packed)
}

/// Apply the inverse reversible component transform (G.2.2) to three planes,
/// in runs of samples shared among `threads`. Each sample depends on its own
/// position alone.
fn inverse_reversible_component_transform(
    threads: &Threads,
    y: &mut [i32],
    db: &mut [i32],
    dr: &mut [i32],
) -> Result<()> {
    if y.len() != db.len() || y.len() != dr.len() {
        return Err(CodestreamError::SizeOverflow);
    }
    let wanted = threads.for_samples(y.len().saturating_mul(3));
    let run = y.len().div_ceil(wanted).max(1);
    threads
        .for_each_part(
            wanted,
            y.chunks_mut(run)
                .zip(db.chunks_mut(run))
                .zip(dr.chunks_mut(run)),
            |((y, db), dr)| transform::inverse_reversible_color_transform(y, db, dr),
        )
        .map_err(|_| {
            invalid(
                None,
                Some(Marker::Cod),
                "inverse reversible component transform overflowed",
            )
        })
}

/// Tile-component geometry, effective coding style and Maxshift value for
/// each slot of the sorted decode set.
#[derive(Clone, Copy)]
struct ComponentGeometry<'a> {
    decode_set: &'a [u16],
    topologies: &'a [Part1PrecinctTopology],
    styles: &'a [CodingStyleMarker],
    /// The wavelet kernels that ATK defines.
    kernels: &'a [Option<Arc<Kernel>>],
    shifts: &'a [Option<u8>],
    windows: &'a [SlotWindow],
    /// Resolution levels discarded; every slot has at least this many
    /// decomposition levels.
    discard_levels: u8,
    /// Checked before each code-block is decoded.
    stop: &'a Stop<'a>,
    /// Ascending indices of the contributions whose mixed code-block method
    /// no packet decides.
    undecided_mixed: &'a [usize],
    /// The bit-plane that starts the arithmetic coding bypass.
    bypass_bitplane: u8,
    /// The quantisers of code-blocks whose precincts have their own, in order
    /// of their keys.
    block_quantisers: &'a [(PacketCodeBlockKey, SubbandQuantiser)],
    headers: &'a EffectiveHeaderState,
    tile: u16,
    /// The Part 2 quantisers.
    quantisers: Option<&'a Quantisers>,
    /// The visual masking of the slots whose retained resolutions have any.
    masks: &'a [Option<Part2VisualMasking>],
    /// Where coefficient planes and code-block scratch are taken from and
    /// kept for later requests.
    reuse: Option<&'a SourceReuse>,
}

/// The largest whole coefficient plane, in samples, that a windowed slot
/// holds when its decode keeps its storage for later requests and the whole
/// planes of its tile fit the decode bound: those of a 2048 by 2048
/// tile-component. A slot with a larger plane holds only the bands its
/// output needs, where [`window_storage_allowance`] or
/// [`ComponentGeometry::windows_are_smaller_together`] finds them worth it.
/// A decode that keeps no storage holds those bands whatever the size of the
/// plane, where [`window_storage_allowance`] alone finds them worth it: the
/// slot would synthesise the same window beside its whole plane. Either
/// holds them only where [`ComponentGeometry::declared_peaks`] prove the
/// windowed synthesis safe, so that no refusal depends on the plane's size.
const LARGE_PLANE_SAMPLES: u64 = 1 << 22;

#[cfg(not(test))]
fn large_plane_samples() -> u64 {
    LARGE_PLANE_SAMPLES
}

#[cfg(test)]
std::thread_local! {
    /// The [`LARGE_PLANE_SAMPLES`] of decodes on this thread, so that small
    /// test images hold bands.
    static LARGE_PLANE: core::cell::Cell<u64> = const { core::cell::Cell::new(LARGE_PLANE_SAMPLES) };
    /// Tile-components decoded into bands rather than a whole plane.
    static BAND_PLANES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// The most samples that one tile's bands and their windowed synthesis
    /// were laid out to hold.
    static WINDOW_SAMPLES: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
fn large_plane_samples() -> u64 {
    LARGE_PLANE.with(core::cell::Cell::get)
}

fn tile_planes_unsupported() -> CodestreamError {
    general_unsupported(
        Some(Marker::Siz),
        UnsupportedConstruct::PacketDecode,
        "the general Part 1 path holds at most 256 Mi coefficients of a tile's whole planes",
    )
}

/// How one tile's slots hold their coefficients and synthesise their output.
struct TileLayout {
    /// The bounded synthesis of each slot that has one.
    plans: Vec<Option<transform::WindowSynthesisPlan>>,
    /// The bands each slot holds in place of its whole plane, if it does.
    bands: Vec<Option<BandPlane>>,
    /// Whether the slots are decoded and synthesised one after another, so
    /// that only one at a time holds more than its output: those of a tile
    /// whose whole planes exceed the decode bound.
    one_by_one: bool,
}

/// Slots that hold their coefficients at the same time, and the code-blocks
/// to decode into them.
struct Pass<'a> {
    slots: core::ops::Range<usize>,
    /// The slot and index of each contribution to visit, or none to visit
    /// all of them.
    order: Option<&'a [(usize, usize)]>,
    /// How many contributions to visit.
    visited: usize,
    /// How many of those may be decoded, which sizes how many threads share
    /// them.
    code_blocks: usize,
}

impl Pass<'_> {
    /// The index of each contribution to visit.
    fn indices(&self) -> impl ExactSizeIterator<Item = usize> + Send + '_ {
        (0..self.visited).map(|at| self.order.map_or(at, |order| order[at].1))
    }
}

impl TileLayout {
    fn bands(&self, slot: usize) -> Option<&BandPlane> {
        self.bands.get(slot)?.as_ref()
    }

    /// Why a slot that holds bands cannot synthesise its window from them.
    /// Storage that could not be had is the error of the synthesis itself. A
    /// tile whose whole planes exceed the decode bound holds bands whatever
    /// its coefficients, and theirs are too large. Any other slot's
    /// coefficients were proved small enough before it held bands.
    fn window_refusal(&self) -> CodestreamError {
        #[cfg(test)]
        assert!(
            self.one_by_one,
            "bands that may be a whole plane are held only where they suffice"
        );
        tile_planes_unsupported()
    }
}

/// A slot's storage when it holds a rectangle of each band instead of the
/// whole plane, one after another and each packed to its own width. Bands
/// are in the order LL, then HL, LH and HH of each resolution from 1.
struct BandPlane {
    bands: Vec<BandRect>,
    samples: usize,
}

/// The half-open columns and rows of the whole plane that one band of a
/// [`BandPlane`] holds, and where its samples start.
#[derive(Debug, Clone, Copy, Default)]
struct BandRect {
    x0: u64,
    y0: u64,
    x1: u64,
    y1: u64,
    start: usize,
}

impl BandRect {
    /// The width, height and storage of the rectangle.
    fn extent(&self) -> Result<(usize, usize, core::ops::Range<usize>)> {
        let width =
            usize::try_from(self.x1 - self.x0).map_err(|_| CodestreamError::SizeOverflow)?;
        let height =
            usize::try_from(self.y1 - self.y0).map_err(|_| CodestreamError::SizeOverflow)?;
        let end = width
            .checked_mul(height)
            .and_then(|samples| samples.checked_add(self.start))
            .ok_or(CodestreamError::SizeOverflow)?;
        Ok((width, height, self.start..end))
    }
}

impl BandPlane {
    fn subbands(resolution: u8) -> &'static [transform::WindowSubband] {
        use transform::WindowSubband;
        if resolution == 0 {
            &[WindowSubband::LowLow]
        } else {
            &[
                WindowSubband::HighLow,
                WindowSubband::LowHigh,
                WindowSubband::HighHigh,
            ]
        }
    }

    fn band_position(resolution: u8, subband: transform::WindowSubband) -> usize {
        use transform::WindowSubband;
        3 * usize::from(resolution)
            - match subband {
                WindowSubband::LowLow => 0,
                WindowSubband::HighLow => 2,
                WindowSubband::LowHigh => 1,
                WindowSubband::HighHigh => 0,
            }
    }

    /// The position in `bands` of the band `contribution` belongs to.
    fn position(contribution: &PacketCodeBlockContribution) -> usize {
        use transform::WindowSubband;
        Self::band_position(
            contribution.resolution,
            match contribution.subband {
                PacketSubbandKind::LowLow => WindowSubband::LowLow,
                PacketSubbandKind::HighLow => WindowSubband::HighLow,
                PacketSubbandKind::LowHigh => WindowSubband::LowHigh,
                PacketSubbandKind::HighHigh => WindowSubband::HighHigh,
            },
        )
    }

    /// Where `contribution`'s part inside the band's rectangle goes.
    fn place(&self, contribution: &PacketCodeBlockContribution) -> Result<Place> {
        let band = self
            .bands
            .get(Self::position(contribution))
            .ok_or(CodestreamError::SizeOverflow)?;
        let (stride, _, storage) = band.extent()?;
        let narrow = |value: u64| usize::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
        // One axis: the part's start in the rectangle and in the code-block,
        // and its length.
        let part = |origin: u32, length: u16, start: u64, end: u64| {
            let origin = u64::from(origin);
            let first = origin.max(start);
            let last = (origin + u64::from(length)).min(end);
            Ok::<_, CodestreamError>((
                narrow(first - start)?,
                narrow(first - origin)?,
                narrow(last.saturating_sub(first))?,
            ))
        };
        let (x, skip_x, width) = part(contribution.x, contribution.width, band.x0, band.x1)?;
        let (y, skip_y, height) = part(contribution.y, contribution.height, band.y0, band.y1)?;
        Ok(Place {
            storage: Some(storage),
            stride,
            origin: (x, y),
            skip: (skip_x, skip_y),
            size: (width, height),
        })
    }

    /// Copy `region` of the band, in whole-plane coordinates, into `values`,
    /// packed to the region's width; `None` when either does not hold it.
    fn copy_band<T: Copy>(
        &self,
        plane: &[T],
        resolution: u8,
        subband: transform::WindowSubband,
        region: transform::AxisAlignedRegion,
        values: &mut [T],
    ) -> Option<()> {
        if values.is_empty() && (region.width == 0 || region.height == 0) {
            return Some(());
        }
        let band = self.bands.get(Self::band_position(resolution, subband))?;
        let (width, _, storage) = band.extent().ok()?;
        let within =
            |origin: u32, start: u64| u32::try_from(u64::from(origin).checked_sub(start)?).ok();
        copy_band(
            plane.get(storage)?,
            width,
            transform::AxisAlignedRegion {
                x: within(region.x, band.x0)?,
                y: within(region.y, band.y0)?,
                ..region
            },
            values,
        )
    }

    /// Whether the slot holds the lowest resolution alone and `output` is
    /// all of it, which [`Self::crop_lowest`] keeps as it is.
    fn is_lowest(&self, output: Part1GridRect) -> bool {
        matches!(
            self.bands.as_slice(),
            [band] if band.start == 0
                && (band.x0, band.y0, band.x1, band.y1)
                    == (output.x0, output.y0, output.x1, output.y1)
                && band.extent().is_ok_and(|(_, _, storage)| storage.end == self.samples)
        )
    }

    /// Keep `output`, a window of the lowest resolution, the one band held.
    fn crop_lowest<T: Copy>(&self, output: Part1GridRect, plane: &mut Vec<T>) -> Result<()> {
        let [band] = self.bands.as_slice() else {
            return Err(CodestreamError::SizeOverflow);
        };
        let (stride, _, _) = band.extent()?;
        let within = |origin: u64, start: u64| {
            origin
                .checked_sub(start)
                .and_then(|origin| usize::try_from(origin).ok())
                .ok_or(CodestreamError::SizeOverflow)
        };
        crop_window(
            plane,
            stride,
            (within(output.x0, band.x0)?, within(output.y0, band.y0)?),
            (within(output.x1, output.x0)?, within(output.y1, output.y0)?),
        )
    }
}

/// Where one code-block's coefficients go: the part of its slot's plane that
/// holds them (all of it, for `None`), the row stride there, and the column
/// and row of the part of the code-block that is held, which starts `skip`
/// columns and rows into the code-block and spans `size`.
struct Place {
    storage: Option<core::ops::Range<usize>>,
    stride: usize,
    origin: (usize, usize),
    skip: (usize, usize),
    size: (usize, usize),
}

impl Place {
    /// Write the held part of `contribution`, whose `coefficients` are
    /// packed to its width, into the slot's `plane` as `sample` values.
    fn write<T>(
        &self,
        plane: &mut [T],
        contribution: &PacketCodeBlockContribution,
        coefficients: &[i32],
        sample: impl Fn(i32) -> T,
    ) -> Result<()> {
        self.write_rows(
            plane,
            1,
            contribution,
            coefficients,
            |destination, source| {
                for (destination, coefficient) in destination.iter_mut().zip(source) {
                    *destination = sample(*coefficient);
                }
                Ok(())
            },
        )
    }

    /// Write the held part of `contribution` into the slot's packed samples
    /// of `component`, as [`reversible_component_samples_to_bytes`] packs
    /// them from a plane.
    fn write_packed(
        &self,
        packed: &mut [u8],
        contribution: &PacketCodeBlockContribution,
        coefficients: &[i32],
        component: &ComponentParameters,
    ) -> Result<()> {
        self.write_rows(
            packed,
            sample_bytes(component),
            contribution,
            coefficients,
            |destination, source| {
                write_component_samples(
                    component.bits_per_sample,
                    component.signed,
                    source,
                    destination,
                )
            },
        )
    }

    /// Run `row` on each held row of `contribution`'s `coefficients` and
    /// the run of `plane` it is written to, of `units` elements a sample.
    fn write_rows<T>(
        &self,
        plane: &mut [T],
        units: usize,
        contribution: &PacketCodeBlockContribution,
        coefficients: &[i32],
        mut row: impl FnMut(&mut [T], &[i32]) -> Result<()>,
    ) -> Result<()> {
        let scaled = |value: usize| {
            value
                .checked_mul(units)
                .ok_or(CodestreamError::SizeOverflow)
        };
        let plane = match &self.storage {
            Some(storage) => plane
                .get_mut(scaled(storage.start)?..scaled(storage.end)?)
                .ok_or(CodestreamError::SizeOverflow)?,
            None => plane,
        };
        let block_width = usize::from(contribution.width);
        let (width, height) = self.size;
        if width == 0 {
            return Ok(());
        }
        let start = |row: usize, stride: usize, column: usize| {
            row.checked_mul(stride)
                .and_then(|offset| offset.checked_add(column))
                .ok_or(CodestreamError::SizeOverflow)
        };
        for index in 0..height {
            let source = start(self.skip.1 + index, block_width, self.skip.0)?;
            let source = coefficients
                .get(source..source + width)
                .ok_or(CodestreamError::SizeOverflow)?;
            let destination = scaled(start(self.origin.1 + index, self.stride, self.origin.0)?)?;
            let destination = plane
                .get_mut(destination..destination + scaled(width)?)
                .ok_or(CodestreamError::SizeOverflow)?;
            row(destination, source)?;
        }
        Ok(())
    }
}

/// Keep the window of `plane`, at row stride `stride`, whose first column and
/// row are `origin` and whose width and height are `size`, packed to its own
/// width.
fn crop_window<T: Copy>(
    plane: &mut Vec<T>,
    stride: usize,
    (x0, y0): (usize, usize),
    (width, height): (usize, usize),
) -> Result<()> {
    if x0.checked_add(width).is_none_or(|end| end > stride)
        || y0
            .checked_add(height)
            .and_then(|rows| rows.checked_mul(stride))
            .is_none_or(|samples| samples > plane.len())
    {
        return Err(CodestreamError::SizeOverflow);
    }
    // Row `row` moves from `(y0 + row) * stride + x0` to `row * width`,
    // never later than where it starts, so moving rows in order
    // overwrites only rows already moved.
    for row in 0..height {
        let start = (y0 + row) * stride + x0;
        plane.copy_within(start..start + width, row * width);
    }
    plane.truncate(width * height);
    Ok(())
}

/// The samples one slot returns and the code-blocks they need.
struct SlotWindow {
    /// The returned samples at the retained resolution, relative to the
    /// tile-component's bounds there; `None` when the slot returns none.
    output: Option<Part1GridRect>,
    /// Per resolution from 0 to the retained one, the Mallat-plane columns
    /// and rows of each band orientation the output needs; `None` keeps
    /// every code-block of the retained resolutions.
    bands: Option<Vec<BandWindow>>,
}

/// Half-open plane intervals of the low-pass and high-pass halves of one
/// decomposed resolution in each direction. Resolution 0 has only the
/// low-pass halves, which hold its LL band.
#[derive(Debug, Clone, Copy, Default)]
struct BandWindow {
    low_x: (u64, u64),
    high_x: (u64, u64),
    low_y: (u64, u64),
    high_y: (u64, u64),
}

impl SlotWindow {
    /// The output of one slot whose retained resolution is that of
    /// `discard_levels`, and, when `cull` is true, the band intervals that
    /// reach it. One level of synthesis (F.3.2) derives an interleaved
    /// sample from interleaved samples at most two places away for the 5-3
    /// filter and four for the 9-7 filter (F.3.8, its four lifting steps
    /// each reaching one place further), and symmetric extension (F.3.7)
    /// only reflects positions back within that distance. The needed
    /// interleaved span widened by that margin and clipped to the
    /// resolution splits into its even (low-pass) and odd (high-pass)
    /// positions (F.3.3), and the low-pass part is the next lower
    /// resolution's needed span.
    fn new(
        topology: &Part1PrecinctTopology,
        transform: WaveletTransform,
        window: ReducedWindow,
        discard_levels: u8,
        cull: bool,
    ) -> Result<Self> {
        let retained = topology
            .resolutions
            .len()
            .checked_sub(1)
            .and_then(|levels| levels.checked_sub(usize::from(discard_levels)))
            .ok_or_else(reduction_beyond_decomposition_levels)?;
        let resolution = |level: usize| {
            topology
                .resolutions
                .get(level)
                .map(|resolution| resolution.bounds)
                .ok_or(CodestreamError::SizeOverflow)
        };
        let top = resolution(retained)?;
        let Some(needed) = window.clip(top) else {
            return Ok(Self {
                output: None,
                bands: None,
            });
        };
        let output = Part1GridRect {
            x0: needed.x0 - top.x0,
            y0: needed.y0 - top.y0,
            x1: needed.x1 - top.x0,
            y1: needed.y1 - top.y0,
        };
        if !cull {
            return Ok(Self {
                output: Some(output),
                bands: None,
            });
        }
        let margin = match transform {
            WaveletTransform::Reversible53 => 2,
            WaveletTransform::Irreversible97 => 4,
        };
        let mut bands = Vec::new();
        bands
            .try_reserve_exact(retained + 1)
            .map_err(|_| CodestreamError::allocation_failed())?;
        bands.resize(retained + 1, BandWindow::default());
        // `needed` is the absolute span needed at `level`, inside its bounds.
        let mut needed = needed;
        for level in (1..=retained).rev() {
            let current = resolution(level)?;
            let low = resolution(level - 1)?;
            let widened = Part1GridRect {
                x0: needed.x0.saturating_sub(margin).max(current.x0),
                y0: needed.y0.saturating_sub(margin).max(current.y0),
                x1: needed.x1.saturating_add(margin).min(current.x1),
                y1: needed.y1.saturating_add(margin).min(current.y1),
            };
            // Even positions of [a, b) are the low-pass indices
            // [ceil(a/2), ceil(b/2)), odd ones the high-pass indices
            // [floor(a/2), floor(b/2)); the low-pass half has the next
            // lower resolution's bounds, the high-pass half starts at
            // floor(x0/2) and follows the low-pass half in the plane.
            let split = |a: u64, b: u64, start: u64, low_start: u64, low_len: u64| {
                (
                    (a.div_ceil(2) - low_start, b.div_ceil(2) - low_start),
                    (low_len + (a / 2 - start / 2), low_len + (b / 2 - start / 2)),
                )
            };
            let (low_x, high_x) = split(widened.x0, widened.x1, current.x0, low.x0, low.width());
            let (low_y, high_y) = split(widened.y0, widened.y1, current.y0, low.y0, low.height());
            bands[level] = BandWindow {
                low_x,
                high_x,
                low_y,
                high_y,
            };
            needed = Part1GridRect {
                x0: widened.x0.div_ceil(2),
                y0: widened.y0.div_ceil(2),
                x1: widened.x1.div_ceil(2),
                y1: widened.y1.div_ceil(2),
            };
        }
        let lowest = resolution(0)?;
        bands[0] = BandWindow {
            low_x: (needed.x0 - lowest.x0, needed.x1 - lowest.x0),
            low_y: (needed.y0 - lowest.y0, needed.y1 - lowest.y0),
            ..BandWindow::default()
        };
        Ok(Self {
            output: Some(output),
            bands: Some(bands),
        })
    }

    /// Whether a code-block of a retained resolution reaches the output.
    fn needs(&self, contribution: &PacketCodeBlockContribution) -> bool {
        if self.output.is_none() {
            return false;
        }
        let Some(bands) = &self.bands else {
            return true;
        };
        let Some(band) = bands.get(usize::from(contribution.resolution)) else {
            return false;
        };
        let (columns, rows) = match contribution.subband {
            PacketSubbandKind::LowLow => (band.low_x, band.low_y),
            PacketSubbandKind::HighLow => (band.high_x, band.low_y),
            PacketSubbandKind::LowHigh => (band.low_x, band.high_y),
            PacketSubbandKind::HighHigh => (band.high_x, band.high_y),
        };
        let meets = |(start, end): (u64, u64), origin: u32, length: u16| {
            let origin = u64::from(origin);
            origin < end && start < origin + u64::from(length)
        };
        meets(columns, contribution.x, contribution.width)
            && meets(rows, contribution.y, contribution.height)
    }

    /// Assert that every band interval this window keeps lies inside the
    /// region of that band which `plan`, the bounded synthesis of the same
    /// output, requires (`required_subband_region`). Every code-block that
    /// [`Self::needs`] keeps then meets the plan's required region of its
    /// band, and the bounded synthesis copies every coefficient the output
    /// depends on.
    #[cfg(test)]
    fn assert_within(&self, plan: &transform::WindowSynthesisPlan) {
        use transform::WindowSubband;
        let Some(bands) = &self.bands else {
            return;
        };
        for (resolution, band) in bands.iter().enumerate() {
            let resolution = u8::try_from(resolution).unwrap();
            for (subband, columns, rows) in [
                (WindowSubband::LowLow, band.low_x, band.low_y),
                (WindowSubband::HighLow, band.high_x, band.low_y),
                (WindowSubband::LowHigh, band.low_x, band.high_y),
                (WindowSubband::HighHigh, band.high_x, band.high_y),
            ] {
                if (subband == WindowSubband::LowLow) != (resolution == 0)
                    || columns.0 >= columns.1
                    || rows.0 >= rows.1
                {
                    continue;
                }
                let required = plan
                    .required_subband_region(resolution, subband)
                    .unwrap_or_else(|| panic!("no {subband:?} region at resolution {resolution}"));
                let within = |(start, end): (u64, u64), origin: u32, length: u32| {
                    u64::from(origin) <= start && end <= u64::from(origin) + u64::from(length)
                };
                assert!(
                    within(columns, required.x, required.width)
                        && within(rows, required.y, required.height),
                    "{subband:?} at resolution {resolution}: {columns:?} by {rows:?} outside {required:?}"
                );
            }
        }
        SUPPORT_CHECKS.with(|count| count.set(count.get() + 1));
    }
}

impl ComponentGeometry<'_> {
    /// The wavelet kernel of `slot`, if ATK defines it.
    fn kernel(&self, slot: usize) -> Option<&Kernel> {
        self.kernels.get(slot)?.as_deref()
    }

    /// The visual masking of `slot`, if any of its retained sub-bands has one.
    fn mask(&self, slot: usize) -> Option<Part2VisualMasking> {
        *self.masks.get(slot)?
    }

    /// The arbitrary decomposition of `slot`, if it has one.
    fn decomposition(&self, slot: usize) -> Option<&Decomposition> {
        self.topologies.get(slot)?.decomposition.as_deref()
    }

    /// The base two logarithm of the gain of the sub-band that a contribution
    /// to `slot` lies in (ISO/IEC 15444-1 Table E.1).
    fn log2_gain(&self, slot: usize, contribution: &PacketCodeBlockContribution) -> u8 {
        if let Some(decomposition) = self.decomposition(slot) {
            let (_, bands) = decomposition.bands_of(contribution.resolution);
            return bands
                .get(usize::from(contribution.subband_index))
                .map_or(0, |band| band.log2_gain());
        }
        match contribution.subband {
            PacketSubbandKind::LowLow => 0,
            PacketSubbandKind::HighLow | PacketSubbandKind::LowHigh => 1,
            PacketSubbandKind::HighHigh => 2,
        }
    }

    fn precinct_quantiser(
        &self,
        contribution: &PacketCodeBlockContribution,
    ) -> Option<SubbandQuantiser> {
        if self.block_quantisers.is_empty() {
            return None;
        }
        let key = PacketCodeBlockKey {
            component_index: contribution.component_index,
            resolution: contribution.resolution,
            subband_index: contribution.subband_index,
            code_block_x: contribution.code_block_x,
            code_block_y: contribution.code_block_y,
        };
        let at = self
            .block_quantisers
            .binary_search_by_key(&key, |(key, _)| *key)
            .ok()?;
        Some(self.block_quantisers[at].1)
    }

    /// The index in QCD order. In arbitrary decompositions the packet
    /// carries a local index within the resolution.
    fn band_index(&self, slot: usize, contribution: &PacketCodeBlockContribution) -> usize {
        let first = self.decomposition(slot).map_or(0, |decomposition| {
            decomposition.bands_of(contribution.resolution).0
        });
        first + usize::from(contribution.subband_index)
    }

    /// Public packet metadata carries only unsigned steps. For a negative
    /// exponent, recover the full step from the effective declaration. A
    /// precinct override already keeps its resolved step with the plan.
    fn irreversible_step(
        &self,
        slot: usize,
        contribution: &PacketCodeBlockContribution,
    ) -> Result<ResolvedStep> {
        if let Some(step) = contribution.irreversible_quantization_step {
            return Ok(step.into());
        }
        if let Some(quantiser) = self.precinct_quantiser(contribution) {
            return quantiser.step.ok_or(CodestreamError::SizeOverflow);
        }
        let declaration = self
            .headers
            .quantization(self.tile, contribution.component_index);
        declaration.quantization.resolved_step(
            self.band_index(slot, contribution),
            self.decomposition(slot),
        )
    }

    /// The quantiser of a contribution to `slot`.
    fn quantiser(&self, slot: usize, contribution: &PacketCodeBlockContribution) -> Quantiser {
        if let Some(quantiser) = self.precinct_quantiser(contribution) {
            return quantiser.quantiser;
        }
        let Some(quantisers) = self.quantisers else {
            return Quantiser::Scalar(0);
        };
        quantisers.get(
            self.tile,
            contribution.component_index,
            self.band_index(slot, contribution),
        )
    }

    /// Refuse contribution `index` when it is the zero-length placeholder of
    /// a mixed code-block whose method no packet decides: read as classic
    /// its included passes would decode through the end-of-data fill, but
    /// read as HT they hold no HT set (ISO/IEC 15444-15 A.4, PDF page 38).
    fn check_decided(&self, index: usize) -> Result<()> {
        if self.undecided_mixed.binary_search(&index).is_ok() {
            return Err(unsupported(
                None,
                None,
                UnsupportedConstruct::Tier1Decode,
                "a mixed code-block whose contributions all carry no bytes has no decided coding method",
            ));
        }
        Ok(())
    }

    /// Give `planes`, one for each slot, the storage of those of `slots`
    /// whose wavelet transform is `transform`, set to `zero`. A plane spans
    /// the slot's retained resolution, [`Self::plane_extent`], at row stride
    /// [`Self::slot_stride`], or holds the bands that `layout` gives it.
    ///
    /// The storage is taken or reserved on the calling thread, so that it
    /// comes from that thread's allocator state as before; the planes are
    /// then set on the threads their samples are worth, one plane to a
    /// thread, so that the first touch of their pages is shared among them.
    /// The planes of slots that `reserved` marks are reserved and left
    /// empty.
    fn allocate<T: Pooled + Send + Sync>(
        &self,
        threads: &Threads,
        layout: &TileLayout,
        slots: core::ops::Range<usize>,
        planes: &mut [Vec<T>],
        (zero, reserved): (T, &[bool]),
        transform: WaveletTransform,
    ) -> Result<()> {
        let mut lens = Vec::new();
        lens.try_reserve_exact(planes.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        lens.resize(planes.len(), None);
        let mut samples = 0_usize;
        for slot in slots {
            if self.style(slot)?.transform != transform {
                continue;
            }
            let len = match layout.bands(slot) {
                Some(bands) => bands.samples,
                None => usize::try_from(self.plane_samples(slot)?)
                    .map_err(|_| CodestreamError::SizeOverflow)?,
            };
            let plane = planes.get_mut(slot).ok_or(CodestreamError::SizeOverflow)?;
            *plane = self
                .reuse
                .and_then(|reuse| reuse.take_plane(len))
                .unwrap_or_default();
            plane.clear();
            plane
                .try_reserve_exact(len)
                .map_err(|_| CodestreamError::allocation_failed())?;
            if reserved.get(slot).copied().unwrap_or(false) {
                continue;
            }
            lens[slot] = Some(len);
            samples = samples.saturating_add(len);
        }
        let mut parts = Vec::new();
        parts
            .try_reserve_exact(lens.iter().flatten().count())
            .map_err(|_| CodestreamError::allocation_failed())?;
        parts.extend(
            planes
                .iter_mut()
                .zip(lens)
                .filter_map(|(plane, len)| Some((plane, len?))),
        );
        threads.for_each_part(
            threads.for_samples(samples),
            parts.into_iter(),
            |(plane, len)| {
                plane.resize(len, zero);
                Ok::<_, CodestreamError>(())
            },
        )
    }

    /// A plane as large as its coefficient plane, set to zero, for each of
    /// `slots` that has visual masking and returns samples. Without any, no
    /// plane at all.
    fn masked_planes<T: IrreversibleSample>(
        &self,
        slots: core::ops::Range<usize>,
        transform: WaveletTransform,
    ) -> Result<Vec<Vec<T>>> {
        if self.masks.iter().all(Option::is_none) {
            return Ok(Vec::new());
        }
        let mut planes = empty_planes(self.decode_set.len())?;
        for slot in slots {
            if self.mask(slot).is_none()
                || self.style(slot)?.transform != transform
                || !self.returns_samples(slot)?
            {
                continue;
            }
            let len = usize::try_from(self.plane_samples(slot)?)
                .map_err(|_| CodestreamError::SizeOverflow)?;
            let plane: &mut Vec<T> = planes.get_mut(slot).ok_or(CodestreamError::SizeOverflow)?;
            plane
                .try_reserve_exact(len)
                .map_err(|_| CodestreamError::allocation_failed())?;
            plane.resize(len, T::ZERO);
        }
        Ok(planes)
    }

    /// Run `pass` for the slots whose wavelet transform is `transform`: once
    /// for all of them, or once for each where `layout` decodes them one by
    /// one.
    fn for_each_pass(
        &self,
        layout: &TileLayout,
        contributions: &[PacketCodeBlockContribution],
        transform: WaveletTransform,
        mut pass: impl FnMut(Pass<'_>) -> Result<()>,
    ) -> Result<()> {
        let slots = self.decode_set.len();
        if !layout.one_by_one {
            return pass(Pass {
                slots: 0..slots,
                order: None,
                visited: contributions.len(),
                code_blocks: self.code_blocks(contributions, transform),
            });
        }
        let mut order = Vec::new();
        for (index, contribution) in contributions.iter().enumerate() {
            if let Some(slot) = self.slot(contribution, transform)
                && self.retains(slot, contribution)?
            {
                order
                    .try_reserve(1)
                    .map_err(|_| CodestreamError::allocation_failed())?;
                order.push((slot, index));
            }
        }
        order.sort_unstable();
        let mut rest = order.as_slice();
        for slot in 0..slots {
            let (own, others) = rest.split_at(rest.partition_point(|entry| entry.0 == slot));
            rest = others;
            if self.style(slot)?.transform == transform {
                pass(Pass {
                    slots: slot..slot + 1,
                    order: Some(own),
                    visited: own.len(),
                    code_blocks: own.len(),
                })?;
            }
        }
        Ok(())
    }

    /// The slot of a contribution to a component whose wavelet transform is
    /// `transform`.
    fn slot(
        &self,
        contribution: &PacketCodeBlockContribution,
        transform: WaveletTransform,
    ) -> Option<usize> {
        let slot = self
            .decode_set
            .binary_search(&contribution.component_index)
            .ok()?;
        (self.styles.get(slot)?.transform == transform).then_some(slot)
    }

    /// How many of `contributions` belong to a component whose wavelet
    /// transform is `transform`: those that may be decoded, which sizes how
    /// many threads share them.
    fn code_blocks(
        &self,
        contributions: &[PacketCodeBlockContribution],
        transform: WaveletTransform,
    ) -> usize {
        contributions
            .iter()
            .filter(|contribution| self.slot(contribution, transform).is_some())
            .count()
    }

    fn style(&self, slot: usize) -> Result<CodingStyleMarker> {
        self.styles
            .get(slot)
            .copied()
            .ok_or(CodestreamError::SizeOverflow)
    }

    fn shift(&self, slot: usize) -> Result<Option<u8>> {
        self.shifts
            .get(slot)
            .copied()
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// Samples of the slot's retained resolution, which its whole synthesis
    /// produces.
    fn retained_samples(&self, slot: usize) -> Result<u64> {
        let bounds = self
            .topologies
            .get(slot)
            .and_then(|topology| {
                topology
                    .resolutions
                    .get(usize::from(self.retained_resolution(slot).ok()?))
            })
            .ok_or(CodestreamError::SizeOverflow)?
            .bounds;
        bounds
            .width()
            .checked_mul(bounds.height())
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// The highest resolution the request keeps in `slot`: `N_L` less the
    /// discarded levels.
    fn retained_resolution(&self, slot: usize) -> Result<u8> {
        let topology = self
            .topologies
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        u8::try_from(topology.resolutions.len())
            .ok()
            .and_then(|resolutions| resolutions.checked_sub(1))
            .and_then(|levels| levels.checked_sub(self.discard_levels))
            .ok_or_else(reduction_beyond_decomposition_levels)
    }

    /// Whether a code-block is entropy decoded and synthesised: it belongs
    /// to a retained resolution and reaches the slot's output.
    fn retains(&self, slot: usize, contribution: &PacketCodeBlockContribution) -> Result<bool> {
        Ok(contribution.resolution <= self.retained_resolution(slot)?
            && self
                .windows
                .get(slot)
                .ok_or(CodestreamError::SizeOverflow)?
                .needs(contribution))
    }

    /// Whether the slot returns any sample, and so is synthesised at all.
    fn returns_samples(&self, slot: usize) -> Result<bool> {
        Ok(self
            .windows
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?
            .output
            .is_some())
    }

    /// Keep the slot's output of a synthesised plane, packed to its own
    /// width. The retained resolution is the top-left region of the plane's
    /// stride, as the synthesis of the retained levels leaves it.
    fn crop_output<T: Copy>(&self, slot: usize, plane: &mut Vec<T>) -> Result<()> {
        if plane.is_empty() {
            return Ok(());
        }
        let Some(output) = self
            .windows
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?
            .output
        else {
            plane.clear();
            return Ok(());
        };
        let narrow = |value: u64| usize::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
        let (x0, y0) = (narrow(output.x0)?, narrow(output.y0)?);
        let (width, height) = (narrow(output.width())?, narrow(output.height())?);
        let stride = self
            .slot_stride(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        crop_window(plane, stride, (x0, y0), (width, height))
    }

    /// The samples the slot returns, relative to its retained resolution.
    fn output(&self, slot: usize) -> Result<Part1GridRect> {
        self.windows
            .get(slot)
            .and_then(|window| window.output)
            .ok_or(CodestreamError::SizeOverflow)
    }

    /// Where `contribution` lies in its slot's storage.
    fn place(
        &self,
        layout: &TileLayout,
        slot: usize,
        contribution: &PacketCodeBlockContribution,
    ) -> Result<Place> {
        match layout.bands(slot) {
            Some(bands) => bands.place(contribution),
            None => Ok(Place {
                storage: None,
                stride: self
                    .slot_stride(slot)
                    .ok_or(CodestreamError::SizeOverflow)?,
                origin: (
                    usize::try_from(contribution.x).map_err(|_| CodestreamError::SizeOverflow)?,
                    usize::try_from(contribution.y).map_err(|_| CodestreamError::SizeOverflow)?,
                ),
                skip: (0, 0),
                size: (
                    usize::from(contribution.width),
                    usize::from(contribution.height),
                ),
            }),
        }
    }

    /// How the tile's slots hold their coefficients, and which of them
    /// synthesise only their output. No coefficient storage is allocated for
    /// a tile that would hold more than
    /// [`MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES`] samples of whole
    /// planes, or more than [`MAX_GENERAL_PART1_WINDOW_SAMPLES`] for the
    /// window of one slot: the request is refused.
    fn layout(
        &self,
        siz: &SizMarker,
        wide_irreversible: bool,
        contributions: &[PacketCodeBlockContribution],
    ) -> Result<TileLayout> {
        let mut planes = Vec::new();
        planes
            .try_reserve_exact(self.decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        for slot in 0..self.decode_set.len() {
            // Visual masking holds a second plane beside the first.
            let planes_held = 1 + u64::from(self.mask(slot).is_some());
            planes.push(self.plane_samples(slot)?.saturating_mul(planes_held));
        }
        let weighted = |planes: &[u64]| {
            let mut planes = planes.iter().copied();
            weighted_decode_samples(siz, self.decode_set, |_| {
                planes.next().ok_or(CodestreamError::SizeOverflow)
            })
        };
        let whole_planes_fit = weighted(&planes)? <= MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES;
        let plans = self.window_plans(whole_planes_fit, |slot| {
            Ok(match self.style(slot)?.transform {
                // Components above 16 bits synthesise whole: their checked
                // synthesis refuses an overflow that the bounded synthesis
                // has no checked form to report.
                WaveletTransform::Reversible53 => !self.wide(siz, slot)?,
                // The transform crate has bounded 9-7 synthesis in `f32`
                // alone.
                WaveletTransform::Irreversible97 => !wide_irreversible,
            })
        })?;
        let together = self.windows_are_smaller_together(&plans, &planes)?;
        // Found for the first slot that asks.
        let mut declared = None;
        let mut bands = Vec::new();
        bands
            .try_reserve_exact(self.decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        for (slot, plan) in plans.iter().enumerate() {
            let samples = planes[slot];
            let allowed = plan.as_ref().is_none_or(|plan| {
                usize::try_from(samples)
                    .is_ok_and(|samples| window_storage(plan) <= window_storage_allowance(samples))
            });
            let windowed = plan.is_some()
                || (self.retained_resolution(slot)? == 0 && self.mask(slot).is_none())
                || !self.returns_samples(slot)?;
            // What a decode keeps must not change how it synthesises, and so
            // its work: only a large plane's slot may exceed the allowance.
            let worthwhile = if samples > large_plane_samples() {
                allowed || together
            } else {
                self.reuse.is_none() && allowed
            };
            // Nor may the size of a plane change what is refused: a slot whose
            // coefficients could overflow whole synthesis holds them all for
            // it, unless its tile's planes are too large to hold.
            let held_as_bands = if !windowed {
                false
            } else if !whole_planes_fit {
                true
            } else if !worthwhile || plan.is_none() {
                worthwhile
            } else {
                if declared.is_none() {
                    declared = Some(self.declared_peaks(siz, contributions)?);
                }
                let peaks = declared
                    .as_ref()
                    .and_then(|peaks| peaks.get(slot))
                    .ok_or(CodestreamError::SizeOverflow)?;
                match self.style(slot)?.transform {
                    WaveletTransform::Reversible53 => reversible_synthesis_fits(peaks),
                    WaveletTransform::Irreversible97 => irreversible_synthesis_fits(peaks),
                }
            };
            bands.push(if held_as_bands {
                planes[slot] = 0;
                let held = self.band_plane(slot, plan.as_ref())?;
                let samples =
                    (held.samples as u64).saturating_add(plan.as_ref().map_or(0, window_storage));
                if samples > MAX_GENERAL_PART1_WINDOW_SAMPLES {
                    return Err(general_unsupported(
                        Some(Marker::Siz),
                        UnsupportedConstruct::PacketDecode,
                        "the general Part 1 path synthesises a window of a tile-component \
                             within 8 Gi samples",
                    ));
                }
                #[cfg(test)]
                WINDOW_SAMPLES.with(|most| most.set(most.get().max(samples)));
                Some(held)
            } else {
                None
            });
        }
        if weighted(&planes)? > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES {
            return Err(tile_planes_unsupported());
        }
        Ok(TileLayout {
            plans,
            bands,
            one_by_one: !whole_planes_fit,
        })
    }

    /// Bounds, from the headers alone, on the magnitudes that
    /// [`record_peak`] will record for each slot, from
    /// [`declared_magnitude`]. Where these bounds prove that whole synthesis
    /// cannot overflow, a slot's window is always synthesised from its bands,
    /// and no refusal depends on a coefficient outside them.
    fn declared_peaks(
        &self,
        siz: &SizMarker,
        contributions: &[PacketCodeBlockContribution],
    ) -> Result<BandPeaks> {
        let mut peaks = band_peaks(self.decode_set.len(), |slot| {
            Ok(usize::from(self.retained_resolution(slot)?) + 1)
        })?;
        for contribution in contributions {
            let Ok(slot) = self.decode_set.binary_search(&contribution.component_index) else {
                continue;
            };
            if !self.retains(slot, contribution)? {
                continue;
            }
            let quantiser = self.quantiser(slot, contribution);
            let largest = declared_steps(contribution, self.shift(slot)?, quantiser);
            // An unusable step size leaves the band unbounded, and the
            // decode of its code-blocks to report it.
            let scale = match self.style(slot)?.transform {
                WaveletTransform::Reversible53 => 1.0,
                WaveletTransform::Irreversible97 => band_step_size::<f32>(
                    siz,
                    self,
                    slot,
                    contribution,
                    self.log2_gain(slot, contribution),
                )
                .map_or(f64::INFINITY, f64::from),
            };
            record_peak(&mut peaks[slot], contribution, largest, scale);
        }
        Ok(peaks)
    }

    /// Whether the slots with a window plan and a plane above
    /// [`LARGE_PLANE_SAMPLES`] hold fewer samples as bands than as whole
    /// planes, window storage included. The slots synthesise one after
    /// another in one storage for each sample type, so a window too large
    /// for [`window_storage_allowance`] beside one plane can still be the
    /// smaller choice for several components.
    fn windows_are_smaller_together(
        &self,
        plans: &[Option<transform::WindowSynthesisPlan>],
        planes: &[u64],
    ) -> Result<bool> {
        let (mut whole, mut bands) = (0_u64, 0_u64);
        let (mut reversible, mut irreversible) = (0_u64, 0_u64);
        for (slot, (plan, samples)) in plans.iter().zip(planes).enumerate() {
            let Some(plan) = plan.as_ref().filter(|_| *samples > large_plane_samples()) else {
                continue;
            };
            whole = whole.saturating_add(*samples);
            bands = bands.saturating_add(window_band_samples(plan));
            let storage = match self.style(slot)?.transform {
                WaveletTransform::Reversible53 => &mut reversible,
                WaveletTransform::Irreversible97 => &mut irreversible,
            };
            *storage = window_storage(plan).max(*storage);
        }
        Ok(bands
            .saturating_add(reversible)
            .saturating_add(irreversible)
            <= whole)
    }

    /// The storage of only the coefficients the slot's output needs: in each
    /// band, the region that `plan`, or the output of an unsynthesised
    /// lowest resolution, reads, whatever the code-blocks it lies in.
    fn band_plane(
        &self,
        slot: usize,
        plan: Option<&transform::WindowSynthesisPlan>,
    ) -> Result<BandPlane> {
        let mut bands = Vec::new();
        if self.returns_samples(slot)? {
            let retained = self.retained_resolution(slot)?;
            bands
                .try_reserve_exact(1 + 3 * usize::from(retained))
                .map_err(|_| CodestreamError::allocation_failed())?;
            if let Some(plan) = plan {
                for resolution in 0..=retained {
                    for subband in BandPlane::subbands(resolution) {
                        bands.push(plan.required_subband_region(resolution, *subband).map_or(
                            BandRect::default(),
                            |region| BandRect {
                                x0: u64::from(region.x),
                                y0: u64::from(region.y),
                                x1: u64::from(region.x) + u64::from(region.width),
                                y1: u64::from(region.y) + u64::from(region.height),
                                start: 0,
                            },
                        ));
                    }
                }
            } else if retained == 0 {
                let output = self.output(slot)?;
                bands.push(BandRect {
                    x0: output.x0,
                    y0: output.y0,
                    x1: output.x1,
                    y1: output.y1,
                    start: 0,
                });
            } else {
                return Err(CodestreamError::SizeOverflow);
            }
        }
        let mut samples = 0_usize;
        for band in &mut bands {
            band.start = samples;
            samples = usize::try_from(
                (band.x1 - band.x0)
                    .checked_mul(band.y1 - band.y0)
                    .ok_or(CodestreamError::SizeOverflow)?,
            )
            .ok()
            .and_then(|band| samples.checked_add(band))
            .ok_or(CodestreamError::SizeOverflow)?;
        }
        #[cfg(test)]
        BAND_PLANES.with(|count| count.set(count.get() + 1));
        Ok(BandPlane { bands, samples })
    }

    /// Samples of the slot's whole coefficient plane.
    fn plane_samples(&self, slot: usize) -> Result<u64> {
        let (width, height) = self.plane_extent(slot)?;
        width
            .checked_mul(height)
            .ok_or(CodestreamError::SizeOverflow)
    }

    fn slot_stride(&self, slot: usize) -> Option<usize> {
        usize::try_from(self.plane_extent(slot).ok()?.0).ok()
    }

    /// The width and height of the slot's coefficient plane: those of its
    /// retained resolution. In the Mallat layout every band of the retained
    /// resolutions lies in that top-left part of the tile-component's
    /// plane, at the same place, so a reduced request holds no coefficient
    /// of the discarded resolutions.
    fn plane_extent(&self, slot: usize) -> Result<(u64, u64)> {
        let topology = self
            .topologies
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        let bounds = if self.discard_levels == 0 {
            topology.tile_component
        } else {
            topology
                .resolutions
                .get(usize::from(self.retained_resolution(slot)?))
                .ok_or(CodestreamError::SizeOverflow)?
                .bounds
        };
        Ok((bounds.width(), bounds.height()))
    }

    /// Whether the slot's component is above 16 bits.
    fn wide(&self, siz: &SizMarker, slot: usize) -> Result<bool> {
        Ok(self
            .decode_set
            .get(slot)
            .and_then(|index| siz.components.get(usize::from(*index)))
            .ok_or(CodestreamError::SizeOverflow)?
            .bits_per_sample
            > MAX_NARROW_PRECISION)
    }

    /// For each slot, the plan that synthesises only its output from the
    /// bands that output needs, where `eligible` admits the slot and
    /// [`Self::window_plan`] finds one; `None` synthesises the slot's whole
    /// retained tile-component.
    fn window_plans(
        &self,
        whole_planes_fit: bool,
        eligible: impl Fn(usize) -> Result<bool>,
    ) -> Result<Vec<Option<transform::WindowSynthesisPlan>>> {
        let mut plans = Vec::new();
        plans
            .try_reserve_exact(self.decode_set.len())
            .map_err(|_| CodestreamError::allocation_failed())?;
        for slot in 0..self.decode_set.len() {
            plans.push(if eligible(slot)? {
                match self.window_plan(slot, self.style(slot)?.transform) {
                    Some(Ok(plan)) => Some(plan),
                    // A failed plan may leave the whole plane to synthesise,
                    // but cannot make an admitted tile appear too large.
                    Some(Err(error)) if !whole_planes_fit && error.is_allocation_failure() => {
                        return Err(CodestreamError::allocation_failed());
                    }
                    _ => None,
                }
            } else {
                None
            });
        }
        Ok(plans)
    }

    /// The bounded synthesis plan of the slot's output, when that output is
    /// a proper part of the retained tile-component and the plan is exact.
    /// The transform crate's plan places each resolution at an even origin
    /// and derives its size from the retained one alone, as F.3 does only
    /// when every synthesised resolution starts at an even column and row
    /// (B-14, F.3.3): that holds exactly when the retained resolution's
    /// origin is a multiple of two to the power of its level, since each
    /// lower resolution's origin is the next one's halved with ceiling. Any
    /// other slot synthesises whole, as do slots that return every sample,
    /// none, or only the unsynthesised lowest resolution, and slots with an
    /// arbitrary decomposition, whose bands the plan does not know, a wavelet
    /// kernel that ATK defines, whose reach it does not, or visual masking,
    /// whose stage takes a whole plane.
    fn window_plan(
        &self,
        slot: usize,
        transform: WaveletTransform,
    ) -> Option<core::result::Result<transform::WindowSynthesisPlan, transform::TransformError>>
    {
        let output = self.windows.get(slot)?.output?;
        let retained = self.retained_resolution(slot).ok()?;
        if retained == 0
            || self.decomposition(slot).is_some()
            || self.kernel(slot).is_some()
            || self.mask(slot).is_some()
        {
            return None;
        }
        let bounds = self
            .topologies
            .get(slot)?
            .resolutions
            .get(usize::from(retained))?
            .bounds;
        let alignment = 1_u64.checked_shl(u32::from(retained))?;
        if bounds.x0 % alignment != 0 || bounds.y0 % alignment != 0 {
            return None;
        }
        if output.x0 == 0
            && output.y0 == 0
            && output.width() == bounds.width()
            && output.height() == bounds.height()
        {
            return None;
        }
        let narrow = |value: u64| u32::try_from(value).ok();
        let region = transform::AxisAlignedRegion {
            x: narrow(output.x0)?,
            y: narrow(output.y0)?,
            width: narrow(output.width())?,
            height: narrow(output.height())?,
        };
        let plan = transform::plan_window_synthesis(
            narrow(bounds.width())?,
            narrow(bounds.height())?,
            retained,
            region,
            match transform {
                WaveletTransform::Reversible53 => transform::WaveletTransform::Reversible53,
                WaveletTransform::Irreversible97 => transform::WaveletTransform::Irreversible97,
            },
        );
        #[cfg(test)]
        if let Ok(plan) = &plan {
            self.windows.get(slot)?.assert_within(plan);
        }
        Some(plan)
    }

    /// The bands that whole synthesis builds, each after its parts: the
    /// decomposed resolutions, lowest first, and before each of them the parts
    /// of it that an arbitrary decomposition splits again.
    fn levels(&self, slot: usize) -> Result<Vec<SynthesisLevel>> {
        let topology = self
            .topologies
            .get(slot)
            .ok_or(CodestreamError::SizeOverflow)?;
        let retained = self.retained_resolution(slot)?;
        let mut levels = Vec::new();
        if let Some(decomposition) = &topology.decomposition {
            levels
                .try_reserve_exact(decomposition.nodes(retained).count())
                .map_err(|_| CodestreamError::allocation_failed())?;
            for node in decomposition.nodes(retained) {
                let resolution = topology.resolution(node.resolution)?;
                let (bounds, x, y) = node.path.project(resolution.bounds);
                levels.push(SynthesisLevel::new(bounds, (x, y), node.split)?);
            }
        } else {
            levels
                .try_reserve_exact(usize::from(retained))
                .map_err(|_| CodestreamError::allocation_failed())?;
            for resolution in topology
                .resolutions
                .iter()
                .skip(1)
                .take(usize::from(retained))
            {
                levels.push(SynthesisLevel::new(
                    resolution.bounds,
                    (0, 0),
                    Split::Joint,
                )?);
            }
        }
        Ok(levels)
    }
}

/// A band that one step of whole synthesis builds in place.
struct SynthesisLevel {
    /// Where the band starts in its slot's plane.
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    /// Whether the band starts at an odd column, and at an odd row.
    odd_x: bool,
    odd_y: bool,
    split: Split,
}

impl SynthesisLevel {
    fn new(bounds: Part1GridRect, (x, y): (u64, u64), split: Split) -> Result<Self> {
        let narrow = |value: u64| usize::try_from(value).map_err(|_| CodestreamError::SizeOverflow);
        Ok(Self {
            x: narrow(x)?,
            y: narrow(y)?,
            width: narrow(bounds.width())?,
            height: narrow(bounds.height())?,
            odd_x: bounds.x0 % 2 == 1,
            odd_y: bounds.y0 % 2 == 1,
            split,
        })
    }

    /// The part of `plane`, whose rows have `stride` samples, from the band's
    /// first sample on. The band is not empty.
    fn part<'a, T>(&self, plane: &'a mut [T], stride: usize) -> Result<&'a mut [T]> {
        self.y
            .checked_mul(stride)
            .and_then(|row| row.checked_add(self.x))
            .and_then(|start| plane.get_mut(start..))
            .ok_or(CodestreamError::SizeOverflow)
    }
}

/// Decode one classic code-block into `coefficients`, which is resized to
/// the code-block area.
#[cfg(test)]
fn decode_code_block(
    payload: &dyn PacketByteSource,
    coding_style: CodingStyleMarker,
    contribution: &PacketCodeBlockContribution,
    irreversible: bool,
    workspace: &mut Part1ComponentDecodeWorkspace,
) -> Result<()> {
    decode_code_block_with_peak(
        payload,
        coding_style,
        contribution,
        PART1_BYPASS_BITPLANE,
        irreversible,
        false,
        workspace,
    )
    .map(|_| ())
}

/// [`decode_code_block`], returning, with `peak`, for an HT code-block the
/// largest magnitude among its coefficients, which [`largest_magnitude`]
/// finds.
fn decode_code_block_with_peak(
    payload: &dyn PacketByteSource,
    coding_style: CodingStyleMarker,
    contribution: &PacketCodeBlockContribution,
    bypass_bitplane: u8,
    irreversible: bool,
    peak: bool,
    workspace: &mut Part1ComponentDecodeWorkspace,
) -> Result<Option<u32>> {
    #[cfg(test)]
    DECODED_CODE_BLOCKS.with(|blocks| blocks.set(blocks.get() + 1));
    if contribution.ht_coded {
        #[cfg(test)]
        DECODED_HT_CODE_BLOCKS.with(|blocks| blocks.set(blocks.get() + 1));
        return decode_ht_code_block(
            payload,
            coding_style,
            contribution,
            irreversible,
            peak,
            workspace,
        );
    }
    // A classic code-block of a mixed tile-component takes its style from
    // SPcod/SPcoc bits 0 to 5 (ISO/IEC 15444-15 Table A.4, PDF page 38).
    let coding_style = CodingStyleMarker {
        code_block_style: coding_style.code_block_style & 0x3f,
        ..coding_style
    };
    let segment =
        code_block_segment_from_source(payload, contribution, &mut workspace.segment_scratch)?;
    let decode_spec = code_block_decode_spec(coding_style, contribution, bypass_bitplane)?;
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
    coefficients
        .try_reserve(decode_spec.dimensions.coefficient_count())
        .map_err(|_| CodestreamError::allocation_failed())?;
    coefficients.resize(decode_spec.dimensions.coefficient_count(), 0);
    if segment.is_empty() {
        #[cfg(test)]
        EMPTY_SEGMENT_CODE_BLOCKS.with(|blocks| blocks.set(blocks.get() + 1));
        // A packet may include coding passes whose bytes all arrive in later
        // packets (B.10.7, PDF page 93), so a layer limit can leave included
        // passes without bytes. They decode through the arithmetic decoder's
        // end-of-data fill (C.3.4, PDF page 117), which this entry admits and
        // the shared Tier-1 entries refuse as damage.
        tier1::decode_code_block_segments_with_end_of_data_fill_outcome(
            segment,
            coding_segments,
            decode_spec,
            coefficients,
            &mut workspace.tier1_scratch,
            irreversible,
        )
    } else if irreversible {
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
    Ok(None)
}

/// The HT set that [`decode_ht_code_block`] decodes, if any carries bytes.
///
/// A set whose Cleanup pass lies below the sub-band's least significant
/// bit-plane codes no magnitude bit, so the last earlier set that does not is
/// decoded instead. With no such set the last set is passed on, and the HT
/// decoder refuses it.
fn decoded_ht_set(contribution: &PacketCodeBlockContribution) -> Option<HtCodeBlockCodingSet> {
    let mut last = None;
    let mut last_above_lsb = None;
    for set in contribution
        .ht_coding_sets()
        .filter(|set| set.cleanup_byte_len > 0)
    {
        if set.missing_most_significant_bitplanes < contribution.available_bitplanes {
            last_above_lsb = Some(set);
        }
        last = Some(set);
    }
    last_above_lsb.or(last)
}

/// Decode one HT code-block (ISO/IEC 15444-15 clause 7) into the same
/// coefficient convention as [`decode_code_block`].
///
/// A decoder may decode any one HT set of a code-block (Annex B.3); this path
/// decodes the last set whose Cleanup segment carries bytes and whose Cleanup
/// pass lies above the sub-band's least significant bit-plane, which holds
/// the most bit-planes. A code-block without a set that carries bytes
/// decodes to zero (Z_blk = 0). Reversible coefficients are halved from the
/// doubled half-step values, exactly as the classic reversible path does.
/// Returns, with `peak`, the largest magnitude among the coefficients.
fn decode_ht_code_block(
    payload: &dyn PacketByteSource,
    coding_style: CodingStyleMarker,
    contribution: &PacketCodeBlockContribution,
    irreversible: bool,
    peak: bool,
    workspace: &mut Part1ComponentDecodeWorkspace,
) -> Result<Option<u32>> {
    let count = usize::from(contribution.width) * usize::from(contribution.height);
    // The HT decoder writes every coefficient of a set it decodes, so only a
    // code-block without one needs its coefficients cleared here.
    workspace
        .coefficient_scratch
        .try_reserve(count.saturating_sub(workspace.coefficient_scratch.len()))
        .map_err(|_| CodestreamError::allocation_failed())?;
    workspace.coefficient_scratch.resize(count, 0);
    let magnitude_bitplanes = contribution.available_bitplanes;
    let Some(set) = decoded_ht_set(contribution) else {
        workspace.coefficient_scratch.fill(0);
        return Ok(peak.then_some(0));
    };
    let bytes =
        code_block_segment_from_source(payload, contribution, &mut workspace.segment_scratch)?;
    let set_bytes = set
        .byte_offset
        .checked_add(set.byte_len)
        .and_then(|end| bytes.get(set.byte_offset..end))
        .ok_or_else(|| invalid(None, None, "an HT set extends beyond its code-block bytes"))?;
    let (cleanup, refinement) = set_bytes
        .split_at_checked(set.cleanup_byte_len)
        .ok_or_else(|| invalid(None, None, "an HT Cleanup segment extends beyond its set"))?;
    // SigProp and MagRef passes that lie below the least significant
    // bit-plane refine nothing, so only the Cleanup pass is decoded (Z_blk
    // = 1); a decoder may stop after any coding pass (ISO/IEC 15444-1
    // B.10.4). The skipped refinement bytes must still meet the segment
    // constraints of ISO/IEC 15444-15 7.1.1, so damage there fails closed.
    let (refinement, coding_passes) = if set.coding_passes > 1
        && u16::from(set.missing_most_significant_bitplanes) + 2 > u16::from(magnitude_bitplanes)
        && set.missing_most_significant_bitplanes < magnitude_bitplanes
    {
        ht::validate_ht_refinement_segment(refinement)
            .map_err(|error| invalid(None, None, error.message))?;
        (&refinement[..0], 1)
    } else {
        (refinement, set.coding_passes)
    };
    let request = ht::HtSetDecodeRequest {
        width: contribution.width,
        height: contribution.height,
        cleanup,
        refinement,
        coding_passes,
        skipped_bitplanes: set.missing_most_significant_bitplanes,
        magnitude_bitplanes,
        vertically_causal: coding_style.code_block_style & 0x08 != 0,
    };
    let coefficients = &mut workspace.coefficient_scratch;
    // Reversible coefficients are the doubled values halved toward zero.
    let form = ht::HtSetForm {
        halved: !irreversible,
        peak,
    };
    #[cfg(all(test, feature = "std"))]
    let decoded = audited_ht_set(&request, coefficients, &mut workspace.ht_scratch, form);
    #[cfg(not(all(test, feature = "std")))]
    let decoded = ht::decode_ht_set_as(&request, coefficients, &mut workspace.ht_scratch, form);
    decoded.map_err(|error| match error.kind {
        _ if error.is_allocation_failure() => CodestreamError::allocation_failed(),
        ht::HtSetDecodeErrorKind::Invalid => invalid(None, None, error.message),
        ht::HtSetDecodeErrorKind::Unsupported => {
            general_unsupported(None, UnsupportedConstruct::HtBlockDecode, error.message)
        }
    })
}

/// In tests, decode each HT set a second time with the project-authored
/// cleanup pass alone, fail on any difference in output or refusal, and count
/// the sets whose cleanup pass the native cleanup kernel decoded.
#[cfg(all(test, feature = "std"))]
fn audited_ht_set(
    request: &ht::HtSetDecodeRequest<'_>,
    coefficients: &mut [i32],
    scratch: &mut ht::HtSetScratch,
    form: ht::HtSetForm,
) -> core::result::Result<Option<u32>, ht::HtSetDecodeError> {
    let (decoded, audit) =
        ht::audit_ht_cleanup(|| ht::decode_ht_set_as(request, coefficients, scratch, form));
    assert_eq!(
        audit.mismatches, 0,
        "the native HT cleanup kernel changed a {}x{} set",
        request.width, request.height
    );
    NATIVE_HT_CLEANUPS.with(|sets| sets.set(sets.get() + audit.native));
    decoded
}

/// Whether a packable slot is packed as its code-blocks are placed: always,
/// except in a test comparing that with packing the synthesised plane.
#[cfg(not(test))]
fn pack_as_placed() -> bool {
    true
}

#[cfg(test)]
fn pack_as_placed() -> bool {
    PACK_AS_PLACED.with(core::cell::Cell::get)
}

/// Keep storage and size errors separate from the sample failure that each
/// synthesis reports in its own terms.
fn synthesis_error(
    error: transform::TransformError,
    samples: impl FnOnce() -> CodestreamError,
) -> CodestreamError {
    if error.is_allocation_failure() || error == transform::TransformError::SizeOverflow {
        error.into()
    } else {
        samples()
    }
}

/// Decode and synthesise the slots coded with the reversible 5-3 transform.
///
/// Code-blocks are decoded on the calling thread and any of `threads`
/// spare, each into its own scratch, and placed one at a time. Each
/// code-block's coefficients depend on its own bytes alone, the
/// code-blocks of one tile-component occupy distinct places in its plane,
/// and each band's peak is a maximum, so neither depends on the order in
/// which code-blocks are placed.
fn reconstruct_reversible(
    payload: &TilePartPayload<'_>,
    siz: &SizMarker,
    geometry: ComponentGeometry<'_>,
    layout: &TileLayout,
    threads: &Threads,
    contributions: &[PacketCodeBlockContribution],
    packable: &[bool],
    storage: &mut Part1ComponentDecodeWorkspace,
    work: &mut GeneralPart1Work,
) -> Result<(Vec<Vec<i32>>, Vec<Option<Vec<u8>>>)> {
    let transform = WaveletTransform::Reversible53;
    let plans = &layout.plans;
    let mut planes = empty_planes(geometry.decode_set.len())?;
    // A `packable` slot whose output is all its coefficients, unsynthesised
    // and uncropped, returns them as its samples, so its code-blocks are
    // packed as they are placed. Its plane's storage is still taken and kept
    // as an unpacked slot's would be, unset.
    let mut direct = Vec::new();
    direct
        .try_reserve_exact(geometry.decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    for slot in 0..geometry.decode_set.len() {
        let unsynthesised = || -> Result<bool> {
            let output = geometry.output(slot)?;
            Ok(match layout.bands(slot) {
                Some(bands) => bands.is_lowest(output),
                None => {
                    let (width, height) = geometry.plane_extent(slot)?;
                    (output.x0, output.y0, output.width(), output.height()) == (0, 0, width, height)
                        && geometry.levels(slot)?.is_empty()
                }
            })
        };
        direct.push(
            packable.get(slot).copied().unwrap_or(false)
                && pack_as_placed()
                && geometry.style(slot)?.transform == transform
                && geometry.returns_samples(slot)?
                && plans.get(slot).is_some_and(Option::is_none)
                && unsynthesised()?,
        );
    }
    let held = |slot: usize| -> Result<usize> {
        match layout.bands(slot) {
            Some(bands) => Ok(bands.samples),
            None => usize::try_from(geometry.plane_samples(slot)?)
                .map_err(|_| CodestreamError::SizeOverflow),
        }
    };
    let mut packed: Vec<Option<Vec<u8>>> = Vec::new();
    packed
        .try_reserve_exact(geometry.decode_set.len())
        .map_err(|_| CodestreamError::allocation_failed())?;
    packed.resize_with(geometry.decode_set.len(), || None);
    let component = |slot: usize| {
        geometry
            .decode_set
            .get(slot)
            .and_then(|index| siz.components.get(usize::from(*index)))
            .ok_or(CodestreamError::SizeOverflow)
    };
    // Every slot records its bands' magnitudes: they also choose the form of
    // its whole synthesis. One with an arbitrary decomposition records none,
    // so its synthesis is checked.
    let mut peaks = band_peaks(geometry.decode_set.len(), |slot| {
        Ok(
            if geometry.style(slot)?.transform == transform
                && geometry.decomposition(slot).is_none()
            {
                usize::from(geometry.retained_resolution(slot)?) + 1
            } else {
                0
            },
        )
    })?;
    geometry.for_each_pass(layout, contributions, transform, |pass| {
        geometry.allocate(
            threads,
            layout,
            pass.slots.clone(),
            &mut planes,
            (0_i32, &direct),
            transform,
        )?;
        for slot in pass.slots.clone() {
            if direct[slot] {
                packed[slot] = Some(zero_component_samples(
                    threads,
                    component(slot)?,
                    held(slot)?,
                )?);
                #[cfg(test)]
                PACKED_AS_PLACED.with(|slots| slots.set(slots.get() + 1));
            }
        }
        let placed = Shared::new((&mut planes, &mut packed, &mut peaks, &mut *work));
        threads.for_each_code_block(
            pass.code_blocks,
            pass.indices(),
            || Scratch::new(geometry.reuse),
            |workspace, _, index| -> Result<()> {
                let contribution = &contributions[index];
                let Some(slot) = geometry.slot(contribution, transform) else {
                    return Ok(());
                };
                if !geometry.retains(slot, contribution)? {
                    return Ok(());
                }
                geometry.stop.check()?;
                geometry.check_decided(index)?;
                // A packed slot is not synthesised, so its bands' magnitudes
                // are not needed.
                let shift = geometry.shift(slot)?;
                let peak = decode_code_block_with_peak(
                    payload,
                    geometry.style(slot)?,
                    contribution,
                    geometry.bypass_bitplane,
                    false,
                    !direct[slot] && shift.is_none(),
                    workspace,
                )?;
                if let Some(shift) = shift {
                    realign_bounded_maxshift_coefficients(
                        &mut workspace.coefficient_scratch,
                        shift,
                    )?;
                }
                let largest = match peak {
                    _ if direct[slot] => None,
                    Some(peak) => Some(peak),
                    None => Some(largest_magnitude(
                        contribution,
                        &workspace.coefficient_scratch,
                    )),
                };
                placed.with(|(planes, packed, peaks, work)| {
                    let place = geometry.place(layout, slot, contribution)?;
                    match &mut packed[slot] {
                        Some(packed) => place.write_packed(
                            packed,
                            contribution,
                            &workspace.coefficient_scratch,
                            component(slot)?,
                        )?,
                        None => place.write(
                            &mut planes[slot],
                            contribution,
                            &workspace.coefficient_scratch,
                            |coefficient| coefficient,
                        )?,
                    }
                    if let Some(largest) = largest {
                        debug_assert!(
                            largest <= declared_magnitude(contribution.available_bitplanes, shift)
                        );
                        record_peak(&mut peaks[slot], contribution, largest, 1.0);
                    }
                    work.code_block(contribution);
                    Ok(())
                })
            },
        )?;

        for slot in pass.slots.clone() {
            let plane = &mut planes[slot];
            if geometry.style(slot)?.transform != transform {
                continue;
            }
            if !geometry.returns_samples(slot)? {
                plane.clear();
                continue;
            }
            if direct[slot] {
                work.whole(&[], geometry.retained_samples(slot)?, transform);
                continue;
            }
            let stride = geometry
                .slot_stride(slot)
                .ok_or(CodestreamError::SizeOverflow)?;
            let bands = layout.bands(slot);
            if let Some(plan) = &plans[slot]
                && reversible_synthesis_fits(&peaks[slot])
                && let Some(report) = synthesise_window(
                    plane,
                    stride,
                    bands,
                    plan,
                    transform::inverse_reversible_5_3_window,
                    storage,
                )?
            {
                work.windowed(&report);
                continue;
            }
            if let Some(bands) = bands {
                if plans[slot].is_some() {
                    return Err(layout.window_refusal());
                }
                // The output is a window of the lowest resolution alone, which
                // needs no synthesis.
                bands.crop_lowest(geometry.output(slot)?, plane)?;
                work.whole(&[], geometry.retained_samples(slot)?, transform);
                continue;
            }
            let levels = geometry.levels(slot)?;
            if let Some(kernel) = geometry.kernel(slot) {
                let scratch = &mut storage.transform_scratch;
                kernel_synthesis::reversible(
                    kernel,
                    kernel_synthesis::Run {
                        plane,
                        stride,
                        levels: &levels,
                        threads,
                        stop: geometry.stop,
                    },
                    scratch,
                )?;
                work.whole(&levels, geometry.retained_samples(slot)?, transform);
                geometry.crop_output(slot, plane)?;
                continue;
            }
            let wide = geometry.wide(siz, slot)?;
            // Both forms give the same samples where the bound holds, and
            // the unchecked one is faster.
            type Plane = fn(
                &mut [i32],
                transform::Reversible53Config,
                &mut [i32],
            ) -> core::result::Result<(), transform::TransformError>;
            type Line = fn(
                &mut [i32],
                usize,
                transform::TransformBand,
                &mut [i32],
            ) -> core::result::Result<(), transform::TransformError>;
            let (synthesise_plane, synthesise_line): (Plane, Line) =
                if reversible_synthesis_fits(&peaks[slot]) {
                    (
                        transform::inverse_reversible_5_3_bounded,
                        transform::inverse_reversible_5_3_line_bounded,
                    )
                } else {
                    (
                        transform::inverse_reversible_5_3,
                        transform::inverse_reversible_5_3_line,
                    )
                };
            for band in &levels {
                let &SynthesisLevel {
                    width,
                    height,
                    odd_x,
                    odd_y,
                    split,
                    ..
                } = band;
                if width == 0 || height == 0 {
                    continue;
                }
                let plane = band.part(plane, stride)?;
                // F.3.6: a length-one signal at an odd coordinate is a lone
                // high-pass sample, reconstructed as half its coefficient. The
                // horizontal pass runs first, so its halving precedes the call.
                if width == 1 && odd_x && split == Split::Joint {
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
                let level = Level {
                    width,
                    height,
                    stride,
                    horizontal: (
                        config.edges.horizontal_low_samples,
                        config.edges.horizontal_first,
                    ),
                    vertical: (
                        config.edges.vertical_low_samples,
                        config.edges.vertical_first,
                    ),
                };
                let synthesised = if split == Split::Joint {
                    threads
                        .synthesise_level_with(
                            plane,
                            level,
                            synthesise_line,
                            |_| true,
                            Some(emuella_j2k_accel::transpose_i32_stripe),
                        )
                        .unwrap_or_else(|| {
                            let scratch = &mut storage.transform_scratch;
                            scratch.clear();
                            resize_transform_scratch(scratch, config.scratch_len())?;
                            synthesise_plane(plane, config, scratch)
                        })
                } else {
                    one_direction::synthesise(
                        plane,
                        level,
                        split,
                        synthesise_line,
                        |sample| sample >> 1,
                        None,
                        &mut storage.transform_scratch,
                    )
                };
                synthesised.map_err(|error| {
                    synthesis_error(error, || {
                        if wide {
                            wide_reconstruction_unsupported()
                        } else {
                            invalid(
                                None,
                                Some(Marker::Cod),
                                "inverse reversible 5-3 synthesis overflowed",
                            )
                        }
                    })
                })?;
                if height == 1 && odd_y && split == Split::Joint {
                    for sample in &mut plane[..width] {
                        *sample >>= 1;
                    }
                }
            }
            work.whole(&levels, geometry.retained_samples(slot)?, transform);
            geometry.crop_output(slot, plane)?;
        }
        if layout.one_by_one {
            // Only the output stays while the other slots decode. A packed
            // slot's storage is kept at the length its plane would have.
            for slot in pass.slots {
                if direct[slot] {
                    planes[slot].shrink_to(held(slot)?);
                } else {
                    planes[slot].shrink_to_fit();
                }
            }
        }
        Ok(())
    })?;
    Ok((planes, packed))
}

/// Decode, dequantise and synthesise the slots coded with the irreversible
/// 9-7 transform, sharing the work among threads as
/// [`reconstruct_reversible`] does.
fn reconstruct_irreversible<T: IrreversibleSample>(
    payload: &TilePartPayload<'_>,
    siz: &SizMarker,
    geometry: ComponentGeometry<'_>,
    layout: &TileLayout,
    threads: &Threads,
    contributions: &[PacketCodeBlockContribution],
    storage: &mut Part1ComponentDecodeWorkspace,
    work: &mut GeneralPart1Work,
) -> Result<Vec<Vec<T>>> {
    let transform = WaveletTransform::Irreversible97;
    let plans = &layout.plans;
    let mut planes = empty_planes(geometry.decode_set.len())?;
    let mut peaks = band_peaks(geometry.decode_set.len(), |slot| {
        Ok(plans
            .get(slot)
            .and_then(Option::as_ref)
            .map_or(0, |plan| plan.levels.len() + 1))
    })?;
    let mut scratch = Vec::new();
    geometry.for_each_pass(layout, contributions, transform, |pass| {
        geometry.allocate(
            threads,
            layout,
            pass.slots.clone(),
            &mut planes,
            (T::ZERO, &[]),
            transform,
        )?;
        let mut masked = geometry.masked_planes::<T>(pass.slots.clone(), transform)?;
        let placed = Shared::new((&mut planes, &mut masked, &mut peaks, &mut *work));
        threads.for_each_code_block(
            pass.code_blocks,
            pass.indices(),
            || Scratch::new(geometry.reuse),
            |workspace, _, index| -> Result<()> {
                let contribution = &contributions[index];
                let Some(slot) = geometry.slot(contribution, transform) else {
                    return Ok(());
                };
                if !geometry.retains(slot, contribution)? {
                    return Ok(());
                }
                let gain = geometry.log2_gain(slot, contribution);
                let delta = band_step_size::<T>(siz, &geometry, slot, contribution, gain)?;
                geometry.stop.check()?;
                geometry.check_decided(index)?;
                let shift = geometry.shift(slot)?;
                let peak = decode_code_block_with_peak(
                    payload,
                    geometry.style(slot)?,
                    contribution,
                    geometry.bypass_bitplane,
                    true,
                    shift.is_none(),
                    workspace,
                )?;
                if let Some(shift) = shift {
                    realign_irreversible_maxshift_coefficients(
                        &mut workspace.coefficient_scratch,
                        shift,
                    )?;
                }
                let quantiser = geometry.quantiser(slot, contribution);
                let trellis_complete =
                    quantiser == Quantiser::Trellis && last_bitplane_is_complete(contribution);
                if trellis_complete {
                    trellis::reconstruct(
                        &mut workspace.coefficient_scratch,
                        usize::from(contribution.width),
                        usize::from(contribution.height),
                    );
                }
                // The irreversible Tier-1 decoder returns coefficients in
                // half-step units with the E.1.1.2 reconstruction offset r = 1/2
                // applied.
                let scale = T::HALF * delta;
                let largest = match peak {
                    Some(peak) => peak,
                    None => largest_magnitude(contribution, &workspace.coefficient_scratch),
                };
                placed.with(|(planes, masked, peaks, work)| {
                    let place = geometry.place(layout, slot, contribution)?;
                    let coefficients = &workspace.coefficient_scratch;
                    let plane = &mut planes[slot];
                    if let Some(mask) = geometry.mask(slot) {
                        // The magnitude bit-planes of the sub-band, without
                        // those that Maxshift adds.
                        let bitplanes = contribution
                            .available_bitplanes
                            .saturating_sub(shift.unwrap_or(0));
                        let step = delta * T::of(1.0 / f64::from(1_u32 << gain.min(31)));
                        let masked = masked.get_mut(slot).ok_or(CodestreamError::SizeOverflow)?;
                        place.write(masked, contribution, coefficients, |coefficient| {
                            let steps = masking_stage::whole_steps(
                                quantiser,
                                trellis_complete,
                                coefficient,
                            );
                            T::scaled(mask.retained(steps, bitplanes) as i32, step)
                        })?;
                    }
                    match quantiser {
                        Quantiser::Scalar(0) => {
                            place.write(plane, contribution, coefficients, |coefficient| {
                                T::scaled(coefficient, scale)
                            })?;
                        }
                        Quantiser::Scalar(deadzone) => {
                            place.write(plane, contribution, coefficients, |coefficient| {
                                T::adjusted(coefficient, deadzone, scale)
                            })?;
                        }
                        // The step of Equation D-1 is the half step, and that
                        // of Equation D-2 the whole one.
                        Quantiser::Trellis if trellis_complete => {
                            let eighth = scale * T::HALF * T::HALF * T::HALF;
                            place.write(plane, contribution, coefficients, |value| {
                                match trellis::offset_eighths(value) {
                                    Some(eighths) => T::scaled(eighths, eighth),
                                    None => T::scaled(value, scale),
                                }
                            })?;
                        }
                        Quantiser::Trellis => {
                            place.write(plane, contribution, coefficients, |coefficient| {
                                T::scaled(trellis::approximate(coefficient), scale)
                            })?;
                        }
                    }
                    // In half steps.
                    debug_assert!(largest / 2 <= declared_steps(contribution, shift, quantiser));
                    let largest = largest.saturating_add(2 * outward_steps(quantiser));
                    record_peak(&mut peaks[slot], contribution, largest, scale.magnitude());
                    work.code_block(contribution);
                    Ok(())
                })
            },
        )?;

        for slot in pass.slots.clone() {
            let plane = &mut planes[slot];
            if geometry.style(slot)?.transform != transform {
                continue;
            }
            if !geometry.returns_samples(slot)? {
                plane.clear();
                continue;
            }
            let stride = geometry
                .slot_stride(slot)
                .ok_or(CodestreamError::SizeOverflow)?;
            if let Some(mask) = geometry.mask(slot) {
                let mut masked =
                    core::mem::take(masked.get_mut(slot).ok_or(CodestreamError::SizeOverflow)?);
                masking_stage::expand(
                    masking_stage::Run {
                        plane,
                        masked: &mut masked,
                        stride,
                        retained: geometry.retained_resolution(slot)?,
                        stop: geometry.stop,
                    },
                    mask,
                    geometry
                        .decode_set
                        .get(slot)
                        .and_then(|index| siz.components.get(usize::from(*index)))
                        .ok_or(CodestreamError::SizeOverflow)?,
                    geometry
                        .topologies
                        .get(slot)
                        .ok_or(CodestreamError::SizeOverflow)?,
                    geometry.style(slot)?,
                )?;
            }
            let bands = layout.bands(slot);
            if let Some(plan) = &plans[slot]
                && irreversible_synthesis_fits(&peaks[slot])
                && let Some(report) =
                    synthesise_window(plane, stride, bands, plan, T::synthesise_window, storage)?
            {
                work.windowed(&report);
                continue;
            }
            if let Some(bands) = bands {
                if plans[slot].is_some() {
                    return Err(layout.window_refusal());
                }
                // The output is a window of the lowest resolution alone, which
                // needs no synthesis.
                bands.crop_lowest(geometry.output(slot)?, plane)?;
                work.whole(&[], geometry.retained_samples(slot)?, transform);
                continue;
            }
            let levels = geometry.levels(slot)?;
            if let Some(kernel) = geometry.kernel(slot) {
                kernel_synthesis::irreversible(
                    kernel,
                    kernel_synthesis::Run {
                        plane,
                        stride,
                        levels: &levels,
                        threads,
                        stop: geometry.stop,
                    },
                    T::line_scratch(storage).unwrap_or(&mut scratch),
                )?;
                work.whole(&levels, geometry.retained_samples(slot)?, transform);
                geometry.crop_output(slot, plane)?;
                continue;
            }
            for band in &levels {
                let &SynthesisLevel {
                    width,
                    height,
                    odd_x,
                    odd_y,
                    split,
                    ..
                } = band;
                if width == 0 || height == 0 {
                    continue;
                }
                let plane = band.part(plane, stride)?;
                // F.3.6, as for the reversible transform.
                if width == 1 && odd_x && split == Split::Joint {
                    for row in 0..height {
                        plane[row * stride] *= T::HALF;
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
                let level = Level {
                    width,
                    height,
                    stride,
                    horizontal: (
                        config.edges.horizontal_low_samples,
                        config.edges.horizontal_first,
                    ),
                    vertical: (
                        config.edges.vertical_low_samples,
                        config.edges.vertical_first,
                    ),
                };
                // `f64` has no line scratch in the kept workspace.
                let scratch = T::line_scratch(storage).unwrap_or(&mut scratch);
                let synthesised = if split == Split::Joint {
                    threads
                        .synthesise_level_with(
                            plane,
                            level,
                            T::synthesise_line,
                            T::all_finite,
                            T::TRANSPOSE,
                        )
                        .unwrap_or_else(|| {
                            scratch.clear();
                            resize_transform_scratch(scratch, config.scratch_len())?;
                            T::synthesise(plane, config, scratch)
                        })
                } else {
                    one_direction::synthesise(
                        plane,
                        level,
                        split,
                        T::synthesise_line,
                        |sample| sample * T::HALF,
                        Some(T::is_finite),
                        scratch,
                    )
                };
                synthesised.map_err(|error| {
                    synthesis_error(error, || {
                        invalid(
                            None,
                            Some(Marker::Cod),
                            "inverse irreversible 9-7 synthesis produced a non-finite sample",
                        )
                    })
                })?;
                if height == 1 && odd_y && split == Split::Joint {
                    for sample in &mut plane[..width] {
                        *sample *= T::HALF;
                    }
                }
            }
            work.whole(&levels, geometry.retained_samples(slot)?, transform);
            geometry.crop_output(slot, plane)?;
        }
        if layout.one_by_one {
            // Only the output stays while the other slots decode.
            for plane in &mut planes[pass.slots] {
                plane.shrink_to_fit();
            }
        }
        Ok(())
    })?;
    Ok(planes)
}

/// The E-3 step size of the irreversible sub-band `contribution` lies in,
/// whose gain has the base two logarithm `gain`.
fn band_step_size<T: IrreversibleSample>(
    siz: &SizMarker,
    geometry: &ComponentGeometry<'_>,
    slot: usize,
    contribution: &PacketCodeBlockContribution,
    gain: u8,
) -> Result<T> {
    let component = siz
        .components
        .get(usize::from(contribution.component_index))
        .ok_or(CodestreamError::SizeOverflow)?;
    let resolved = geometry.irreversible_step(slot, contribution)?;
    // E-3 scales by a power of two. Factor a negative exponent into
    // the scale just like excess gain in an arbitrary decomposition.
    let step = resolved
        .unsigned()
        .unwrap_or(transform::IrreversibleQuantizationStep {
            exponent: 0,
            mantissa: resolved.mantissa,
        });
    let part1 = gain.min(2);
    let extra = i16::from(gain - part1) - resolved.exponent.min(0);
    // At most six extra bits from a negative exponent with seven
    // guards, and four from three joint splits of an arbitrary level.
    let factor = 1_i32
        .checked_shl(extra as u32)
        .filter(|factor| *factor > 0)
        .ok_or(CodestreamError::SizeOverflow)?;
    T::delta(step, component.bits_per_sample, part1)
        .map(|step| {
            if extra == 0 {
                step
            } else {
                T::scaled(factor, step)
            }
        })
        .map_err(|_| invalid(None, Some(Marker::Qcd), "quantisation step is out of range"))
}

/// Per slot, the largest magnitude of the coefficients placed in each band,
/// by resolution from 0 and band in the order LL (at resolution 0 alone), HL,
/// LH, HH. Slots without resolutions record none.
type BandPeaks = Vec<Vec<[f64; 4]>>;

/// The unrecorded peaks of `slots` slots, each of as many resolutions as
/// `resolutions` gives it.
fn band_peaks(slots: usize, resolutions: impl Fn(usize) -> Result<usize>) -> Result<BandPeaks> {
    let mut peaks = Vec::new();
    peaks
        .try_reserve_exact(slots)
        .map_err(|_| CodestreamError::allocation_failed())?;
    for slot in 0..slots {
        let resolutions = resolutions(slot)?;
        let mut bands = Vec::new();
        bands
            .try_reserve_exact(resolutions)
            .map_err(|_| CodestreamError::allocation_failed())?;
        bands.resize(resolutions, [0.0; 4]);
        peaks.push(bands);
    }
    Ok(peaks)
}

/// The largest magnitude among a code-block's decoded coefficients. Threads
/// find it before they take the planes to place the code-block.
fn largest_magnitude(contribution: &PacketCodeBlockContribution, coefficients: &[i32]) -> u32 {
    let count = usize::from(contribution.width) * usize::from(contribution.height);
    coefficients
        .iter()
        .take(count)
        .map(|coefficient| coefficient.unsigned_abs())
        .max()
        .unwrap_or(0)
}

/// The bound, in quantiser steps, that the headers alone give the magnitudes
/// of a code-block of `coded` bit-planes, decoded and, with a Maxshift value
/// of `shift`, realigned.
/// Decoded magnitudes, the reconstruction offset included, stay below two to
/// the power of the sub-band's bit-planes: the classic decoder codes no higher
/// plane, and the HT decoder refuses a larger magnitude. Realignment (H.1)
/// leaves a coefficient below `2^shift` as it is and divides any other by
/// `2^shift`.
fn declared_magnitude(coded: u8, shift: Option<u8>) -> u32 {
    let planes = shift.map_or(coded, |shift| {
        coded.min(shift.max(coded.saturating_sub(shift)))
    });
    1_u32.checked_shl(u32::from(planes)).unwrap_or(u32::MAX)
}

/// How many steps, at most, `quantiser` moves a magnitude out from that of the
/// Part 1 quantiser: one for a wider deadzone (Equation C-3 of ISO/IEC
/// 15444-2). A trellis coded index is reconstructed below its magnitude as
/// that quantiser gives it.
fn outward_steps(quantiser: Quantiser) -> u32 {
    u32::from(matches!(quantiser, Quantiser::Scalar(..=-1)))
}

/// The bound, in steps, that the headers alone give the magnitudes of a
/// code-block once `quantiser` reconstructs them.
fn declared_steps(
    contribution: &PacketCodeBlockContribution,
    shift: Option<u8>,
    quantiser: Quantiser,
) -> u32 {
    declared_magnitude(contribution.available_bitplanes, shift)
        .saturating_add(outward_steps(quantiser))
}

/// Whether the decoded coding passes of a code-block end with a cleanup pass
/// of its least significant bit-plane, so that every bit of its indices is
/// decoded. A later packet cannot add a byte to such a code-block, since it
/// would have to add a coding pass.
fn last_bitplane_is_complete(contribution: &PacketCodeBlockContribution) -> bool {
    let bitplanes = u16::from(contribution.available_bitplanes);
    if contribution.ht_coded {
        return decoded_ht_set(contribution)
            .is_some_and(|set| u16::from(set.missing_most_significant_bitplanes) + 1 == bitplanes);
    }
    // The first bit-plane has a cleanup pass alone, and each other one has
    // three passes (ISO/IEC 15444-1 D.3).
    let coded = bitplanes.saturating_sub(contribution.missing_most_significant_bitplanes.into());
    coded > 0 && contribution.coding_passes >= 3 * coded - 2
}

/// Record `largest`, the largest magnitude of a placed code-block, whose
/// coefficients are placed multiplied by a factor of magnitude `scale`. A
/// factor that is not finite records an unbounded band, as does a resolution
/// outside the slot's plan, so that the slot synthesises whole.
fn record_peak(
    bands: &mut [[f64; 4]],
    contribution: &PacketCodeBlockContribution,
    largest: u32,
    scale: f64,
) {
    if bands.is_empty() {
        return;
    }
    let peak = if scale.is_finite() {
        f64::from(largest) * scale
    } else {
        f64::INFINITY
    };
    let band = match contribution.subband {
        PacketSubbandKind::LowLow => 0,
        PacketSubbandKind::HighLow => 1,
        PacketSubbandKind::LowHigh => 2,
        PacketSubbandKind::HighHigh => 3,
    };
    match bands.get_mut(usize::from(contribution.resolution)) {
        Some(entry) => entry[band] = entry[band].max(peak),
        None => bands[0][0] = f64::INFINITY,
    }
}

/// Whether no value of the whole-plane reversible 5-3 synthesis (F.3.8.1)
/// of bands whose magnitudes `bands` bounds can leave `i32`, so that its
/// checked synthesis succeeds and the bounded synthesis, whose arithmetic
/// wraps, computes the same values. One lifting pass from a low-pass half
/// bounded by `low` and a high-pass half bounded by `high` forms sums no
/// larger than `2 (low + high) + 8` and leaves values no larger than
/// `low + 2 high + 4`; each level filters the rows, then the columns.
/// Every value here is an integer below 2^53, so `f64` holds it exactly.
fn reversible_synthesis_fits(bands: &[[f64; 4]]) -> bool {
    let limit = f64::from(i32::MAX);
    let pass = |low: f64, high: f64| -> Option<f64> {
        (2.0 * (low + high) + 8.0 <= limit).then_some(low + 2.0 * high + 4.0)
    };
    synthesis_fits(bands, pass)
}

/// Whether every value of the whole-plane irreversible 9-7 synthesis
/// (F.3.8.2) of bands whose magnitudes `bands` bounds stays below 2^100, so
/// that its `f32` samples stay finite and its finiteness check passes. One
/// pass scales by at most 1.25 (K and 1/K), then applies the four lifting
/// steps with each coefficient's magnitude rounded up (δ, γ, β and α at most
/// 0.45, 0.9, 0.06 and 1.6, each on the sum of two neighbours), with one per
/// cent added for rounding.
fn irreversible_synthesis_fits(bands: &[[f64; 4]]) -> bool {
    /// 2^100.
    const LIMIT: f64 = 1_267_650_600_228_229_401_496_703_205_376.0;
    let pass = |low: f64, high: f64| -> Option<f64> {
        let (low, high) = (1.25 * low, 1.25 * high);
        let low = low + 0.9 * high;
        let high = high + 1.8 * low;
        let low = low + 0.12 * high;
        let high = high + 3.2 * low;
        let bound = 1.01 * low.max(high);
        (bound <= LIMIT).then_some(bound)
    };
    synthesis_fits(bands, pass)
}

/// Apply `pass` to the rows of each level, whose upper half joins the
/// lower resolution's values and HL and whose lower half joins LH and HH,
/// and then to the columns, which join those two halves.
fn synthesis_fits(bands: &[[f64; 4]], pass: impl Fn(f64, f64) -> Option<f64>) -> bool {
    let Some((lowest, levels)) = bands.split_first() else {
        return false;
    };
    let mut low_low = lowest[0];
    if low_low.is_nan() {
        return false;
    }
    for [_, high_low, low_high, high_high] in levels {
        let Some(next) = pass(low_low, *high_low)
            .zip(pass(*low_high, *high_high))
            .and_then(|(upper, lower)| pass(upper, lower))
        else {
            return false;
        };
        low_low = next;
    }
    true
}

/// A bounded synthesis of one window plan's output.
type WindowSynthesis<T> =
    fn(
        &transform::WindowCoefficientPlane<T>,
        &transform::WindowSynthesisPlan,
        &mut transform::WindowSynthesisWorkspace<T>,
        bool,
    ) -> core::result::Result<transform::WindowSynthesisReport, transform::TransformError>;

/// Synthesise only `plan`'s output from the band regions it needs of
/// `plane`, a slot's coefficients at row stride `stride` in the Mallat
/// layout that whole synthesis reads, replace `plane` by that output, packed
/// to its own width, and return the synthesis's report. With `held`,
/// `plane` holds those bands instead of the whole layout. Return `None`,
/// leaving `plane` unchanged, when the bounded synthesis cannot run: when
/// its storage would exceed [`window_storage_allowance`] of a whole `plane`,
/// or cannot be reserved beside one. The caller then synthesises the whole
/// plane. With `held` there is no whole plane to fall back on, so storage
/// that cannot be reserved is the error. The storage lives in `storage`, the
/// tile thread's workspace, which the next windowed tile-component of the
/// same sample type reuses: reversible
/// (`i32`) and irreversible (`f32`) windows keep separate storage. Each
/// buffer of that storage grows to the largest that any window has needed of
/// it, so windows of different shapes could together keep more than any one
/// of them needs; storage of a sample type that a synthesis leaves beyond the
/// estimate of the largest window synthesised with the workspace, of either
/// type, is released. A tile thread therefore keeps at most that largest
/// window's storage for each sample type between windows, so at most twice
/// it when it has synthesised windows of both, and holds at most one more
/// such estimate while synthesising one.
fn synthesise_window<T: Pooled>(
    plane: &mut Vec<T>,
    stride: usize,
    held: Option<&BandPlane>,
    plan: &transform::WindowSynthesisPlan,
    synthesise: WindowSynthesis<T>,
    storage: &mut Part1ComponentDecodeWorkspace,
) -> Result<Option<transform::WindowSynthesisReport>> {
    match window_synthesis(plane, stride, held, plan, synthesise, storage) {
        Err(error) if held.is_some() && error.is_allocation_failure() => {
            Err(CodestreamError::allocation_failed())
        }
        synthesised => Ok(synthesised.unwrap_or(None)),
    }
}

/// [`synthesise_window`], with the error of a synthesis that failed.
fn window_synthesis<T: Pooled>(
    plane: &mut Vec<T>,
    stride: usize,
    held: Option<&BandPlane>,
    plan: &transform::WindowSynthesisPlan,
    synthesise: WindowSynthesis<T>,
    storage: &mut Part1ComponentDecodeWorkspace,
) -> core::result::Result<Option<transform::WindowSynthesisReport>, transform::TransformError> {
    let samples = window_storage(plan);
    if held.is_none() && samples > window_storage_allowance(plane.len()) {
        return Ok(None);
    }
    storage.largest_window_storage = storage.largest_window_storage.max(samples);
    let largest = storage.largest_window_storage;
    let Some((kept_coefficients, workspace)) = T::window(storage) else {
        return Ok(None);
    };
    #[cfg(test)]
    let fresh = kept_coefficients.is_none() && workspace.retained_heap_bytes() == 0;
    // Resetting zeroes every band, as a new plane starts.
    if let Some(coefficients) = kept_coefficients.as_mut() {
        coefficients.reset_for_plan(plan)?;
    } else {
        *kept_coefficients = Some(transform::WindowCoefficientPlane::new(plan)?);
    }
    let Some(coefficients) = kept_coefficients.as_mut() else {
        return Ok(None);
    };
    let bands = core::iter::once((0, transform::WindowSubband::LowLow)).chain(
        plan.levels.iter().flat_map(|level| {
            [
                transform::WindowSubband::HighLow,
                transform::WindowSubband::LowHigh,
                transform::WindowSubband::HighHigh,
            ]
            .map(|subband| (level.resolution, subband))
        }),
    );
    for (resolution, subband) in bands {
        let band = coefficients.band_mut(resolution, subband)?;
        let copied = match held {
            Some(bands) => {
                bands.copy_band(plane, resolution, subband, band.region, &mut band.values)
            }
            None => copy_band(plane, stride, band.region, &mut band.values),
        };
        if copied.is_none() {
            return Ok(None);
        }
    }
    let report = synthesise(coefficients, plan, workspace, false)?;
    if workspace.output_region() != plan.output_region
        || u64::try_from(workspace.output().len()).ok() != Some(plan.output_region.sample_count())
    {
        return Ok(None);
    }
    // The storage a first synthesis holds is within the bound it was
    // admitted by.
    let unit = core::mem::size_of::<T>().max(1) as u64;
    #[cfg(test)]
    assert!(
        !fresh
            || coefficients
                .sample_count()
                .saturating_add(workspace.retained_heap_bytes() / unit)
                <= samples,
        "window storage exceeds its estimate"
    );
    plane.clear();
    plane.extend_from_slice(workspace.output());
    let kept = coefficients
        .retained_values()
        .saturating_add(workspace.retained_heap_bytes() / unit);
    if kept > largest {
        *kept_coefficients = None;
        *workspace = transform::WindowSynthesisWorkspace::default();
    }
    // Kept storage of this sample type may hold more than this window needs,
    // from a larger window, but no more than the largest window synthesised
    // with the workspace. The other sample type's storage is bounded alike.
    #[cfg(test)]
    assert!(
        kept_coefficients
            .as_ref()
            .map_or(0, transform::WindowCoefficientPlane::retained_values)
            + workspace.retained_heap_bytes() / unit
            <= largest,
        "kept window storage exceeds the largest window's estimate"
    );
    #[cfg(test)]
    WINDOWED_SYNTHESES.with(|count| count.set(count.get() + 1));
    Ok(Some(report))
}

/// Fraction of a slot's coefficient plane, as a divisor, that window storage
/// may add beside it, however large the plane.
const WINDOW_STORAGE_DIVISOR: usize = 2;

/// Samples up to which window storage may be twice the plane's: half of a
/// 1024 by 1024 tile-component's. The narrow tile-components at the edges of
/// a tiled image then synthesise the same windows as the others do, and
/// windowing adds at most this many samples per thread to one.
const WINDOW_STORAGE_SMALL_PLANE: usize = 1 << 19;

/// Samples that window storage may always use, however small the plane:
/// those of one largest code-block. A windowed synthesis may add up to this
/// many samples beside a smaller plane, reused by the next windowed
/// tile-component of the thread.
const WINDOW_STORAGE_FLOOR: u64 = 1 << 12;

/// The most samples a bounded synthesis may hold beside a coefficient plane
/// of `plane_samples` samples: half of the plane, or twice the plane up to
/// [`WINDOW_STORAGE_SMALL_PLANE`], or [`WINDOW_STORAGE_FLOOR`], whichever is
/// largest. A whole plane stays allocated while its window synthesises, so
/// this bounds what windowing adds to a decode's working set. Slots that
/// hold bands in place of their planes may exceed it
/// ([`ComponentGeometry::windows_are_smaller_together`]).
fn window_storage_allowance(plane_samples: usize) -> u64 {
    (plane_samples / WINDOW_STORAGE_DIVISOR)
        .max(
            plane_samples
                .saturating_mul(2)
                .min(WINDOW_STORAGE_SMALL_PLANE),
        )
        .try_into()
        .unwrap_or(u64::MAX)
        .max(WINDOW_STORAGE_FLOOR)
}

/// Samples the bounded synthesis of `plan` holds: its copy of every band
/// region the plan reads, and the workspace that
/// `WindowSynthesisWorkspace::reserve_for_plan` reserves for the plan, which
/// is all the scalar window kernels use. Saturates rather than overflows.
fn window_storage(plan: &transform::WindowSynthesisPlan) -> u64 {
    let mut largest = plan.lowest_low_low.sample_count();
    let (mut horizontal_low, mut horizontal_high, mut line) = (0_u64, 0_u64, 1_u64);
    for level in &plan.levels {
        largest = largest.max(level.output.sample_count());
        let width = u64::from(level.output.width);
        horizontal_low = horizontal_low.max(width * u64::from(level.low_low.height));
        horizontal_high = horizontal_high.max(width * u64::from(level.low_high.height));
        line = line
            .max(u64::from(level.low_low.width) + u64::from(level.high_low.width))
            .max(u64::from(level.low_high.width) + u64::from(level.high_high.width))
            .max(u64::from(level.low_low.height) + u64::from(level.low_high.height));
    }
    window_band_samples(plan)
        .saturating_add(largest.saturating_mul(2))
        .saturating_add(horizontal_low)
        .saturating_add(horizontal_high)
        .saturating_add(line.saturating_mul(2))
}

/// The samples of every band region that `plan` reads.
fn window_band_samples(plan: &transform::WindowSynthesisPlan) -> u64 {
    plan.levels
        .iter()
        .flat_map(|level| [level.high_low, level.low_high, level.high_high])
        .fold(plan.lowest_low_low.sample_count(), |samples, band| {
            samples.saturating_add(band.sample_count())
        })
}

/// Copy `region` of `plane`, at row stride `stride`, into `values`, packed
/// to the region's width; `None` when it does not fit either.
fn copy_band<T: Copy>(
    plane: &[T],
    stride: usize,
    region: transform::AxisAlignedRegion,
    values: &mut [T],
) -> Option<()> {
    let narrow = |value: u32| usize::try_from(value).ok();
    let (x, y) = (narrow(region.x)?, narrow(region.y)?);
    let (width, height) = (narrow(region.width)?, narrow(region.height)?);
    if x.checked_add(width)? > stride || values.len() != width.checked_mul(height)? {
        return None;
    }
    for row in 0..height {
        let start = y.checked_add(row)?.checked_mul(stride)?.checked_add(x)?;
        values
            .get_mut(row * width..(row + 1) * width)?
            .copy_from_slice(plane.get(start..start.checked_add(width)?)?);
    }
    Some(())
}

/// The sample type of irreversible reconstruction: `f32`, as the profile
/// routes use, for components up to 16 bits, and `f64` above, where `f32`
/// cannot hold the dequantised magnitudes exactly.
trait IrreversibleSample: Pooled + Send + Sync + Real + Into<f64> + core::ops::MulAssign {
    const ZERO: Self;
    const HALF: Self;
    const TRANSPOSE: Option<threads::Transpose<Self>> = None;

    /// The magnitude of a value, as `f64`.
    fn magnitude(self) -> f64;

    /// Bounded 9-7 synthesis of one window plan's output.
    fn synthesise_window(
        coefficients: &transform::WindowCoefficientPlane<Self>,
        plan: &transform::WindowSynthesisPlan,
        workspace: &mut transform::WindowSynthesisWorkspace<Self>,
        collect_stage_timings: bool,
    ) -> core::result::Result<transform::WindowSynthesisReport, transform::TransformError>;

    /// The E-3 step size of one sub-band.
    fn delta(
        step: transform::IrreversibleQuantizationStep,
        precision: u8,
        gain: u8,
    ) -> core::result::Result<Self, transform::TransformError>;

    /// A doubled half-step coefficient scaled by `scale`.
    fn scaled(coefficient: i32, scale: Self) -> Self;

    /// [`Self::scaled`], with the magnitude of a coefficient that is not zero
    /// first reduced by `deadzone` parts of 2^15 of a step (Equations C-1 and
    /// C-3 of ISO/IEC 15444-2).
    fn adjusted(coefficient: i32, deadzone: i16, scale: Self) -> Self;

    /// One level of 9-7 synthesis (F.3.8).
    fn synthesise(
        plane: &mut [Self],
        config: transform::Irreversible97Config,
        scratch: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError>;

    /// One line of [`Self::synthesise`], for each row and then each column.
    fn synthesise_line(
        line: &mut [Self],
        low_samples: usize,
        first: transform::TransformBand,
        work: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError>;

    /// Whether a sample is finite, as [`Self::synthesise`] requires of every
    /// sample before and after it.
    fn is_finite(sample: &Self) -> bool;

    /// Keep the predicate concrete and reduce without an early exit so
    /// the compiler can test several independent samples at once.
    fn all_finite(line: &[Self]) -> bool {
        line.iter()
            .fold(true, |valid, sample| valid & Self::is_finite(sample))
    }

    /// The inverse irreversible component transform (G.3).
    fn inverse_component_transform(
        y: &mut [Self],
        cb: &mut [Self],
        cr: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError>;
}

impl IrreversibleSample for f32 {
    const ZERO: Self = 0.0;
    const HALF: Self = 0.5;
    const TRANSPOSE: Option<threads::Transpose<Self>> =
        Some(emuella_j2k_accel::transpose_f32_stripe);

    fn magnitude(self) -> f64 {
        f64::from(self).magnitude()
    }

    fn synthesise_window(
        coefficients: &transform::WindowCoefficientPlane<Self>,
        plan: &transform::WindowSynthesisPlan,
        workspace: &mut transform::WindowSynthesisWorkspace<Self>,
        collect_stage_timings: bool,
    ) -> core::result::Result<transform::WindowSynthesisReport, transform::TransformError> {
        transform::inverse_irreversible_9_7_window(
            coefficients,
            plan,
            workspace,
            collect_stage_timings,
        )
    }

    fn delta(
        step: transform::IrreversibleQuantizationStep,
        precision: u8,
        gain: u8,
    ) -> core::result::Result<Self, transform::TransformError> {
        step.delta(precision, gain)
    }

    fn scaled(coefficient: i32, scale: Self) -> Self {
        coefficient as f32 * scale
    }

    fn adjusted(coefficient: i32, deadzone: i16, scale: Self) -> Self {
        f64::adjusted(coefficient, deadzone, scale.into()) as Self
    }

    fn synthesise(
        plane: &mut [Self],
        config: transform::Irreversible97Config,
        scratch: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_9_7(plane, config, scratch)
    }

    fn synthesise_line(
        line: &mut [Self],
        low_samples: usize,
        first: transform::TransformBand,
        work: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_9_7_f32_line(line, low_samples, first, work)
    }

    fn is_finite(sample: &Self) -> bool {
        sample.is_finite()
    }

    fn inverse_component_transform(
        y: &mut [Self],
        cb: &mut [Self],
        cr: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_color_transform(y, cb, cr)
    }
}

impl IrreversibleSample for f64 {
    const ZERO: Self = 0.0;
    const HALF: Self = 0.5;

    fn magnitude(self) -> f64 {
        if self < 0.0 { -self } else { self }
    }

    /// The transform crate has no `f64` bounded synthesis, and no `f64` slot
    /// plans one.
    fn synthesise_window(
        _coefficients: &transform::WindowCoefficientPlane<Self>,
        _plan: &transform::WindowSynthesisPlan,
        _workspace: &mut transform::WindowSynthesisWorkspace<Self>,
        _collect_stage_timings: bool,
    ) -> core::result::Result<transform::WindowSynthesisReport, transform::TransformError> {
        Err(transform::TransformError::InvalidWindow)
    }

    fn delta(
        step: transform::IrreversibleQuantizationStep,
        precision: u8,
        gain: u8,
    ) -> core::result::Result<Self, transform::TransformError> {
        step.delta_f64(precision, gain)
    }

    fn scaled(coefficient: i32, scale: Self) -> Self {
        f64::from(coefficient) * scale
    }

    fn adjusted(coefficient: i32, deadzone: i16, scale: Self) -> Self {
        // In half steps, where a coefficient that is not zero is at least
        // three and the adjustment below two, so no sign changes.
        let adjustment = f64::from(deadzone) / f64::from(1 << 14);
        f64::from(coefficient) * scale - f64::from(coefficient.signum()) * adjustment * scale
    }

    fn synthesise(
        plane: &mut [Self],
        config: transform::Irreversible97Config,
        scratch: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_9_7_f64(plane, config, scratch)
    }

    fn synthesise_line(
        line: &mut [Self],
        low_samples: usize,
        first: transform::TransformBand,
        work: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_9_7_f64_line(line, low_samples, first, work)
    }

    fn is_finite(sample: &Self) -> bool {
        sample.is_finite()
    }

    fn inverse_component_transform(
        y: &mut [Self],
        cb: &mut [Self],
        cr: &mut [Self],
    ) -> core::result::Result<(), transform::TransformError> {
        transform::inverse_irreversible_color_transform_f64(y, cb, cr)
    }
}

/// One empty plane per slot, for the irreversible sample type a tile does
/// not use.
fn empty_planes<T>(slots: usize) -> Result<Vec<Vec<T>>> {
    let mut planes = Vec::new();
    planes
        .try_reserve_exact(slots)
        .map_err(|_| CodestreamError::allocation_failed())?;
    planes.resize_with(slots, Vec::new);
    Ok(planes)
}

/// Bound on the magnitude of an irreversible sample before rounding. It is
/// far outside every admitted component range, so clamping to it first
/// changes no output, and below it every `f64` converts to `i64` exactly.
const WIDE_ROUNDING_BOUND: f64 = (1_u64 << 40) as f64;

/// Round a reconstructed irreversible sample to the nearest integer, ties to
/// even, as the `f32` profile routes do.
pub(crate) fn round_ties_even_f64_to_i64(value: f64) -> Result<i64> {
    if !value.is_finite() {
        return Err(invalid(
            None,
            None,
            "irreversible reconstruction produced a non-finite sample",
        ));
    }
    let value = value.clamp(-WIDE_ROUNDING_BOUND, WIDE_ROUNDING_BOUND);
    let truncated = value as i64;
    // Exact: both operands lie within 2^40 and share the integer part.
    let fraction = value - truncated as f64;
    Ok(
        if fraction > 0.5 || (fraction == 0.5 && truncated & 1 != 0) {
            truncated + 1
        } else if fraction < -0.5 || (fraction == -0.5 && truncated & 1 != 0) {
            truncated - 1
        } else {
            truncated
        },
    )
}

/// Pack the samples of one component of any admitted precision: the inverse
/// DC level shift (G.1.2, PDF page 153) for an unsigned component, clamping
/// to the component's range, and `div_ceil(8)` little-endian bytes per
/// sample. A signed sample is sign-extended to its storage width.
fn wide_component_samples_to_bytes(
    component: &ComponentParameters,
    samples: impl ExactSizeIterator<Item = Result<i64>>,
) -> Result<Vec<u8>> {
    let precision = component.bits_per_sample;
    if precision == 0 || precision > MAX_GENERAL_PART1_PRECISION {
        return Err(general_unsupported(
            Some(Marker::Siz),
            UnsupportedConstruct::SamplePrecision,
            "the general Part 1 path admits 1- to 32-bit components",
        ));
    }
    let half = 1_i64 << (precision - 1);
    let (minimum, maximum, level_shift) = if component.signed {
        (-half, half - 1, 0)
    } else {
        (0, (half << 1) - 1, half)
    };
    let bytes_per_sample = usize::from(precision.div_ceil(8));
    let output_len = samples
        .len()
        .checked_mul(bytes_per_sample)
        .ok_or(CodestreamError::SizeOverflow)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(output_len)
        .map_err(|_| CodestreamError::allocation_failed())?;
    for sample in samples {
        let value = sample?.saturating_add(level_shift).clamp(minimum, maximum);
        output.extend_from_slice(&value.to_le_bytes()[..bytes_per_sample]);
    }
    Ok(output)
}

/// A reconstruction of a component above 16 bits that leaves the 32-bit
/// working range. Every sub-band fits the 30-plane store, yet the
/// reconstructed values of a transform level can still exceed it, so this is
/// a limit of the path rather than proof of damage.
fn wide_reconstruction_unsupported() -> CodestreamError {
    general_unsupported(
        Some(Marker::Cod),
        UnsupportedConstruct::SamplePrecision,
        "wide component reconstruction exceeds the 32-bit working range",
    )
}

/// The inverse reversible component transform (G.2, equations G-5 to G-7,
/// page 154) for components above 16 bits. Their chroma differences may
/// each fit 32 bits while their sum does not, so the transform is evaluated
/// in 64-bit arithmetic; every result must fit the 32-bit working range.
fn inverse_wide_reversible_component_transform(
    y: &mut [i32],
    db: &mut [i32],
    dr: &mut [i32],
) -> Result<()> {
    if y.len() != db.len() || y.len() != dr.len() {
        return Err(CodestreamError::SizeOverflow);
    }
    for ((y, db), dr) in y.iter_mut().zip(db.iter_mut()).zip(dr.iter_mut()) {
        let (luma, blue_difference, red_difference) =
            (i64::from(*y), i64::from(*db), i64::from(*dr));
        let green = luma - (blue_difference + red_difference).div_euclid(4);
        let narrow =
            |value: i64| i32::try_from(value).map_err(|_| wide_reconstruction_unsupported());
        *y = narrow(red_difference + green)?;
        *db = narrow(green)?;
        *dr = narrow(blue_difference + green)?;
    }
    Ok(())
}

/// Undo Maxshift scaling (H.1, PDF page 156) on irreversible Tier-1 output.
///
/// Each value is a doubled half-step magnitude `2|q| + 2^p`, where `p` is the
/// lowest decoded bit-plane and `2^p` is the E.1.1.2 reconstruction offset
/// r = 1/2 at that plane. A coefficient belongs to the region of interest
/// exactly when `|q| >= 2^s`, which is when the doubled value reaches
/// `2^(s + 1)`. Its magnitude is divided by `2^s`. When `p >= s` the offset
/// scales with it; otherwise every plane of the realigned magnitude was
/// decoded and the offset is r = 1/2 at plane 0 (equation E-6). Background
/// coefficients and every sign are unchanged.
fn realign_irreversible_maxshift_coefficients(coefficients: &mut [i32], shift: u8) -> Result<()> {
    let shift = u32::from(shift);
    let threshold = 1_u32
        .checked_shl(shift + 1)
        .ok_or(CodestreamError::SizeOverflow)?;
    for coefficient in coefficients {
        let doubled = coefficient.unsigned_abs();
        if doubled < threshold {
            continue;
        }
        let realigned = if doubled.trailing_zeros() >= shift {
            doubled >> shift
        } else {
            #[cfg(not(test))]
            let offset = 1;
            #[cfg(test)]
            let offset = u32::from(!ROI_RECONSTRUCTION_AT_ZERO.get());
            ((doubled >> (shift + 1)) << 1) | offset
        };
        let realigned = i32::try_from(realigned).map_err(|_| CodestreamError::SizeOverflow)?;
        *coefficient = if coefficient.is_negative() {
            -realigned
        } else {
            realigned
        };
    }
    Ok(())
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
        SyntheticComponent, SyntheticPacketHeaders, SyntheticPacketLengths, SyntheticPoc,
        SyntheticQuantisation, SyntheticRoi, SyntheticSpec, SyntheticTileOverride,
        SyntheticTilePartOrder, empty_packet_tile, encode, reduced_reference, synthetic_component,
        synthetic_component_around_centre,
    };

    const BYPASS: u8 = 0x01;
    const RESET: u8 = 0x02;
    const TERMALL: u8 = 0x04;
    const VCAUSAL: u8 = 0x08;
    const PTERM: u8 = 0x10;
    const SEGSYM: u8 = 0x20;

    /// The expected output plane: `div_ceil(8)` little-endian bytes per
    /// sample, sign-extended for a signed component.
    fn packed(component: &SyntheticComponent) -> Vec<u8> {
        let bytes = usize::from(component.bits_per_sample.div_ceil(8));
        component
            .samples
            .iter()
            .flat_map(|value| value.to_le_bytes()[..bytes].to_vec())
            .collect()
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

    fn unpacked(bits: u8, signed: bool, bytes: &[u8]) -> Vec<i64> {
        let width = usize::from(bits.div_ceil(8));
        bytes
            .chunks_exact(width)
            .map(|chunk| {
                let mut value = [0_u8; 8];
                value[..width].copy_from_slice(chunk);
                let value = i64::from_le_bytes(value);
                let unused = 64 - 8 * width as u32;
                if signed {
                    (value << unused) >> unused
                } else {
                    value
                }
            })
            .collect()
    }

    /// Compare one decoded plane with its original: exactly for the lossless
    /// 5-3 path, and within one for the finely quantised 9-7 path.
    fn assert_matches(
        spec: &SyntheticSpec,
        decoded: &DecodedComponent,
        original: &SyntheticComponent,
        context: &str,
    ) {
        assert_matches_within(spec, decoded, original, context, 1);
    }

    /// As [`assert_matches`], with the 9-7 peak error bounded by `tolerance`.
    fn assert_matches_within(
        spec: &SyntheticSpec,
        decoded: &DecodedComponent,
        original: &SyntheticComponent,
        context: &str,
        tolerance: i64,
    ) {
        let lossy = spec.irreversible
            || spec
                .component_coding
                .iter()
                .any(|(_, coding)| coding.irreversible)
            || spec.tile_overrides.iter().any(|entry| {
                ((entry.cod || entry.coc) && entry.coding.irreversible)
                    || entry
                        .component_coding
                        .iter()
                        .any(|(_, coding)| coding.irreversible)
            });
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
        assert!(
            worst <= tolerance,
            "{context}: peak error {worst} for {spec:?}"
        );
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

    /// Wide components as (precision, signed, span): a span below the
    /// precision centres the samples so that the sub-bands keep within the
    /// 30-plane coefficient store.
    fn wide_components(
        spec: &SyntheticSpec,
        formats: &[(u8, bool, u8)],
    ) -> Vec<SyntheticComponent> {
        formats
            .iter()
            .enumerate()
            .map(|(index, (bits, signed, span))| {
                let (width, height) = spec.component_dimensions(index);
                let seed = index as u32 + 11;
                if span == bits {
                    synthetic_component(*bits, *signed, width, height, seed)
                } else {
                    synthetic_component_around_centre(*bits, *signed, *span, width, height, seed)
                }
            })
            .collect()
    }

    /// Encode, decode and compare `originals`, with the 9-7 peak error
    /// bounded by `tolerance`.
    fn assert_wide_round_trip(
        spec: &SyntheticSpec,
        originals: &[SyntheticComponent],
        tolerance: i64,
    ) -> Vec<u8> {
        let bytes = encode(spec, originals);
        let codestream = parse(&bytes).unwrap();
        assert!(is_general_part1_codestream(&bytes, &codestream), "{spec:?}");
        let decoded = decode_general_part1(&bytes, None, None)
            .unwrap_or_else(|error| panic!("{spec:?}: {error}"));
        assert_eq!(decoded.components.len(), originals.len());
        for (index, (decoded, original)) in decoded.components.iter().zip(originals).enumerate() {
            let bytes = usize::from(original.bits_per_sample.div_ceil(8));
            assert_eq!(decoded.samples.len(), original.samples.len() * bytes);
            assert_matches_within(
                spec,
                decoded,
                original,
                &alloc::format!("component {index}"),
                tolerance,
            );
        }
        bytes
    }

    #[test]
    fn wide_precisions_round_trip_losslessly() {
        let mut spec = base();
        spec.decomposition_levels = 2;
        // Full-range samples while every sub-band fits 30 bit-planes, then
        // centred samples up to the 32-bit bound.
        for (bits, span) in [
            (17, 17),
            (20, 20),
            (24, 24),
            (25, 25),
            (28, 24),
            (30, 26),
            (31, 26),
            (32, 26),
        ] {
            for signed in [false, true] {
                let originals = wide_components(&spec, &[(bits, signed, span)]);
                assert_wide_round_trip(&spec, &originals, 0);
            }
        }
        // Components of different widths, each with its own QCC, and the
        // reversible component transform at 20 bits.
        spec.component_qcc = true;
        let mixed = [
            (8, false, 8),
            (17, true, 17),
            (24, false, 24),
            (32, true, 20),
        ];
        assert_wide_round_trip(&spec, &wide_components(&spec, &mixed), 0);
        spec.component_qcc = false;
        spec.component_transform = true;
        let rct = [(20, false, 20), (20, false, 20), (20, false, 20)];
        assert_wide_round_trip(&spec, &wide_components(&spec, &rct), 0);
    }

    #[test]
    fn wide_reversible_component_transform_keeps_chroma_sums_beyond_i32() {
        // Level-shifted R and B of 0.6 * 2^30 over G of -0.6 * 2^30 in even
        // columns, and 0.3 * 2^30 over 0 in odd ones: each chroma difference
        // and every sub-band fits, but Db + Dr reaches 2.4 * 2^30.
        let mut spec = SyntheticSpec::new(16, 6);
        spec.decomposition_levels = 1;
        spec.layers = 2;
        spec.component_transform = true;
        let unit = 1_i64 << 30;
        for (bits, signed) in [(32, false), (32, true), (31, false)] {
            let centre = if signed { 0 } else { 1_i64 << (bits - 1) };
            let plane = |even: i64, odd: i64| SyntheticComponent {
                bits_per_sample: bits,
                signed,
                samples: (0..16 * 6)
                    .map(|index| centre + if index % 2 == 0 { even } else { odd })
                    .collect(),
            };
            let red = plane(unit * 6 / 10, unit * 3 / 10);
            let green = plane(-unit * 6 / 10, 0);
            let originals = [red.clone(), green, red];
            assert_wide_round_trip(&spec, &originals, 0);
        }
        // A chroma sum whose reconstruction leaves the 32-bit range is a
        // limit of the path, refused with a typed error.
        let (mut y, mut db, mut dr) = (vec![i32::MAX], vec![i32::MAX], vec![0]);
        assert!(matches!(
            inverse_wide_reversible_component_transform(&mut y, &mut db, &mut dr),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::SamplePrecision,
                ..
            })
        ));
    }

    #[test]
    fn wide_components_count_twice_towards_the_request_bound() {
        let spec = base();
        let bytes = encode(
            &spec,
            &components(&spec, &[(8, false), (8, false), (8, false)]),
        );
        let mut siz = parse(&bytes).unwrap().siz;
        (siz.reference_grid_width, siz.reference_grid_height) = (8192, 8192);
        (siz.image_origin_x, siz.image_origin_y) = (0, 0);
        let plane = MAX_NATIVE_PART1_COMPONENT_DECODE_SAMPLES;
        assert_eq!(image_component_samples(&siz, &siz.components[0]), plane);
        assert_eq!(
            weighted_decode_samples(&siz, &[0, 1, 2], |component| Ok(image_component_samples(
                &siz, component
            )))
            .unwrap(),
            3 * plane
        );
        siz.components[2].bits_per_sample = 17;
        // One wide component doubles every component of the request,
        // because its tile may reconstruct them all in `f64`.
        assert_eq!(
            weighted_decode_samples(&siz, &[0, 1], |component| Ok(image_component_samples(
                &siz, component
            )))
            .unwrap(),
            2 * plane
        );
        assert_eq!(
            weighted_decode_samples(&siz, &[0, 2], |component| Ok(image_component_samples(
                &siz, component
            )))
            .unwrap(),
            4 * plane
        );
        assert!(
            weighted_decode_samples(&siz, &[0, 1, 2], |component| Ok(image_component_samples(
                &siz, component
            )))
            .unwrap()
                > MAX_GENERAL_PART1_AGGREGATE_DECODE_SAMPLES
        );
    }

    #[test]
    fn thirty_two_bit_components_fill_the_thirty_plane_store() {
        // With no decomposition the single LL sub-band carries the
        // level-shifted samples, so its magnitudes need exactly 30 planes.
        let mut spec = SyntheticSpec::new(19, 13);
        spec.decomposition_levels = 0;
        spec.layers = 2;
        for signed in [false, true] {
            let mut originals = wide_components(&spec, &[(32, signed, 31)]);
            let centre = if signed { 0 } else { 1_i64 << 31 };
            let peak = originals[0]
                .samples
                .iter()
                .map(|sample| (sample - centre).unsigned_abs())
                .max()
                .unwrap();
            assert!((1 << 29..1 << 30).contains(&peak), "peak magnitude {peak}");
            let bytes = assert_wide_round_trip(&spec, &originals, 0);
            assert_eq!(parse(&bytes).unwrap().siz.components[0].bits_per_sample, 32);
            // One more magnitude plane no longer fits the coefficient store.
            originals[0].samples[0] = centre - (1 << 30);
            let bytes = encode(&spec, &originals);
            let codestream = parse(&bytes).unwrap();
            assert!(matches!(
                admit_general_part1_codestream(&bytes, &codestream),
                Err(CodestreamError::Unsupported {
                    construct: UnsupportedConstruct::Tier1Decode,
                    marker: Some(Marker::Qcd),
                    ..
                })
            ));
            assert!(matches!(
                decode_general_part1(&bytes, None, None),
                Err(CodestreamError::Unsupported {
                    construct: UnsupportedConstruct::Tier1Decode,
                    ..
                })
            ));
        }
    }

    #[test]
    fn wide_irreversible_components_reconstruct_in_double_precision() {
        let mut spec = base();
        spec.decomposition_levels = 2;
        spec.irreversible = true;
        spec.quantisation = SyntheticQuantisation::Expounded;
        // Steps of a quarter or finer keep every sample within one.
        for bits in [17, 20, 24, 25] {
            for signed in [false, true] {
                let originals = wide_components(&spec, &[(bits, signed, bits)]);
                assert_wide_round_trip(&spec, &originals, 1);
            }
        }
        // A tile with a wide 9-7 component reconstructs its narrow 9-7
        // components in `f64` too, and the irreversible component transform
        // combines them.
        spec.component_qcc = true;
        let mixed = [(12, false, 12), (20, true, 20), (24, false, 24)];
        assert_wide_round_trip(&spec, &wide_components(&spec, &mixed), 1);
        spec.component_qcc = false;
        spec.component_transform = true;
        let ict = [(20, false, 20), (20, false, 20), (20, false, 20)];
        assert_wide_round_trip(&spec, &wide_components(&spec, &ict), 1);

        // At 32 bits the five-bit exponent bounds the finest step at
        // 2^(32 + gain - 31) (E-3), from 2 for LL to 8 for HH. Each
        // coefficient is then within half a step, which two levels of
        // synthesis spread to a few steps of the output.
        spec.component_transform = false;
        spec.guard_bits = 0;
        for signed in [false, true] {
            let originals = wide_components(&spec, &[(32, signed, 24)]);
            assert_wide_round_trip(&spec, &originals, 16);
        }
    }

    #[test]
    fn precision_beyond_thirty_two_bits_is_refused() {
        let spec = base();
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let ssiz = first_marker(&bytes, 0xff51) + 40;
        for (value, signed) in [(0x20, false), (0xa0, true), (0x25, false), (0xa5, true)] {
            let mut wide = bytes.clone();
            wide[ssiz] = value;
            let codestream = parse(&wide).unwrap();
            assert_eq!(codestream.siz.components[0].signed, signed);
            assert!(!is_general_part1_codestream(&wide, &codestream));
            assert_refused(&wide, UnsupportedConstruct::SamplePrecision);
        }
    }

    #[test]
    fn magnitude_bit_planes_beyond_the_store_are_refused_at_admission() {
        let spec = base();
        let bytes = encode(&spec, &components(&spec, &[(16, false)]));
        let qcd = first_marker(&bytes, 0xff5c);
        let guard = bytes[qcd + 4] >> 5;
        // Mb = G + exponent - 1 (E-2): 30 planes are admitted, 31 are not.
        let mut thirty = bytes.clone();
        thirty[qcd + 5] = (31 - guard) << 3;
        assert!(admit_general_part1_codestream(&thirty, &parse(&thirty).unwrap()).is_ok());
        let mut beyond = bytes.clone();
        beyond[qcd + 5] = (32 - guard) << 3;
        let codestream = parse(&beyond).unwrap();
        assert!(!is_general_part1_codestream(&beyond, &codestream));
        assert!(matches!(
            admit_general_part1_codestream(&beyond, &codestream),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::Tier1Decode,
                marker: Some(Marker::Qcd),
                ..
            })
        ));
    }

    #[test]
    fn wide_samples_pack_little_endian_and_clamp() {
        let component = |bits_per_sample, signed| ComponentParameters {
            bits_per_sample,
            signed,
            horizontal_separation: 1,
            vertical_separation: 1,
        };
        let pack = |bits, signed, values: &[i64]| {
            wide_component_samples_to_bytes(
                &component(bits, signed),
                values.iter().map(|value| Ok(*value)),
            )
            .unwrap()
        };
        assert_eq!(
            pack(17, false, &[-65_536, 65_535, 70_000, -70_000]),
            [0, 0, 0, 0xff, 0xff, 1, 0xff, 0xff, 1, 0, 0, 0]
        );
        assert_eq!(
            pack(20, true, &[-1, 524_287, -600_000]),
            [0xff, 0xff, 0xff, 0xff, 0xff, 0x07, 0x00, 0x00, 0xf8]
        );
        assert_eq!(
            pack(
                32,
                false,
                &[i64::from(i32::MIN), i64::from(i32::MAX), i64::MAX]
            ),
            [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]
        );
        assert_eq!(
            pack(32, true, &[i64::MIN, -1, 1 << 40]),
            [
                0, 0, 0, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f
            ]
        );
        assert_eq!(pack(9, true, &[-256, 255]), [0, 0xff, 0xff, 0]);
        let failing = [Ok(0), Err(CodestreamError::SizeOverflow)];
        assert!(
            wide_component_samples_to_bytes(&component(24, false), failing.into_iter()).is_err()
        );
        assert!(matches!(
            wide_component_samples_to_bytes(&component(33, false), [Ok(0)].into_iter()),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::SamplePrecision,
                ..
            })
        ));
    }

    #[test]
    fn wide_rounding_is_ties_to_even_and_bounded() {
        let round = |value: f64| round_ties_even_f64_to_i64(value).unwrap();
        assert_eq!(
            [2.5, 3.5, -2.5, -3.5, 0.49, -0.51, 2_147_483_647.4].map(round),
            [2, 4, -2, -4, 0, -1, 2_147_483_647]
        );
        assert_eq!(round(1e300), 1 << 40);
        assert_eq!(round(-1e300), -(1 << 40));
        assert!(round_ties_even_f64_to_i64(f64::NAN).is_err());
        assert!(round_ties_even_f64_to_i64(f64::INFINITY).is_err());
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

        // An RGN can be admitted only when its contents can be read.
        let rgn = insert_main_header(&bytes, &[0xff, 0x5e, 0x00, 0x05, 0x00, 0x00, 0x02]);
        let codestream = parse(&rgn).unwrap();
        assert!(!is_general_part1_profile(&codestream));
        assert!(matches!(
            admit_general_part1(&codestream),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::MarkerSegment,
                marker: Some(Marker::Rgn),
                ..
            })
        ));
        assert!(is_general_part1_codestream(&rgn, &codestream));

        // A tile COC for component 0 alone gives the tile's components
        // different code-block styles (A.6.2), which the complete admission
        // accepts.
        let coc = [
            0xff, 0x53, 0x00, 0x09, 0x00, 0x00, 0x03, 0x01, 0x00, VCAUSAL, 0x01,
        ];
        let heterogeneous = insert_tile_header(&bytes, &coc);
        let codestream = parse(&heterogeneous).unwrap();
        assert!(is_general_part1_codestream(&heterogeneous, &codestream));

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

    /// Decode `spec` and require every 5-3 component in `exact` to match its
    /// input exactly, with the others within the lossy bound.
    fn assert_mixed_round_trip(spec: &SyntheticSpec, formats: &[(u8, bool)], exact: &[usize]) {
        let originals = components(spec, formats);
        let bytes = encode(spec, &originals);
        let decoded = decode_general_part1(&bytes, None, None)
            .unwrap_or_else(|error| panic!("{spec:?}: {error}"));
        for (index, (decoded, original)) in decoded.components.iter().zip(&originals).enumerate() {
            if exact.contains(&index) {
                assert!(
                    decoded.samples == packed(original),
                    "component {index}: {spec:?}"
                );
            } else {
                assert_matches(
                    spec,
                    decoded,
                    original,
                    &alloc::format!("component {index}"),
                );
            }
        }
    }

    /// A POC volume from (resolution, component) starts to (layer,
    /// resolution, component) ends.
    fn poc_volume(
        (resolution_start, component_start): (u8, u16),
        (layer_end, resolution_end, component_end): (u16, u8, u16),
        progression: ProgressionOrder,
    ) -> SyntheticPoc {
        SyntheticPoc {
            resolution_start,
            component_start,
            layer_end,
            resolution_end,
            component_end,
            progression,
        }
    }

    /// Per-component coding with its own decomposition levels and transform.
    fn component_coding(levels: u8, irreversible: bool) -> SyntheticSpec {
        let mut coding = base();
        coding.decomposition_levels = levels;
        coding.irreversible = irreversible;
        coding
    }

    #[test]
    fn heterogeneous_component_coding_round_trips_in_every_progression_order() {
        let mut shallow = component_coding(1, false);
        shallow.code_block_exponents = (2, 4);
        shallow.code_block_style = BYPASS | TERMALL;
        shallow.precincts = Some(vec![(2, 2), (3, 3)]);
        let mut deep = component_coding(5, true);
        deep.code_block_exponents = (4, 3);
        deep.quantisation = SyntheticQuantisation::Derived;
        let mut flat = component_coding(0, false);
        flat.code_block_style = SEGSYM | VCAUSAL;
        for progression in ORDERS {
            for precincts in [false, true] {
                let mut spec = base();
                spec.progression = progression;
                if precincts {
                    explicit_precincts(&mut spec);
                }
                spec.component_coding =
                    vec![(1, shallow.clone()), (2, deep.clone()), (3, flat.clone())];
                assert_mixed_round_trip(
                    &spec,
                    &[(8, false), (10, true), (8, false), (6, false)],
                    &[0, 1, 3],
                );
            }
        }

        // Subsampled components at an odd origin, with POC volumes whose
        // resolution ranges reach past some components' levels (B.12).
        let mut spec = base();
        spec.image_origin = (3, 1);
        spec.tile_origin = (1, 0);
        spec.sampling = vec![(1, 1), (2, 1), (1, 2), (2, 2)];
        spec.component_coding = vec![(1, shallow.clone()), (2, deep.clone()), (3, flat)];
        spec.pocs = vec![
            poc_volume((0, 0), (2, 2, 4), ProgressionOrder::Rpcl),
            poc_volume((1, 0), (3, 6, 2), ProgressionOrder::Pcrl),
            poc_volume((0, 1), (3, 6, 4), ProgressionOrder::Cprl),
            poc_volume((0, 0), (3, 6, 4), ProgressionOrder::Lrcp),
        ];
        assert_mixed_round_trip(
            &spec,
            &[(8, false), (10, true), (12, false), (6, false)],
            &[0, 1, 3],
        );
    }

    #[test]
    fn heterogeneous_component_coding_with_component_transforms_round_trips() {
        // Components 0 to 2 share the 5-3 transform under the RCT; the
        // others may use any transform and their own decomposition levels.
        let mut spec = base();
        spec.component_transform = true;
        let mut quantised = component_coding(2, true);
        quantised.quantisation = SyntheticQuantisation::Expounded;
        spec.component_coding = vec![(1, component_coding(4, false)), (3, quantised)];
        assert_mixed_round_trip(&spec, &[(8, false); 4], &[0, 1, 2]);

        // The ICT with 9-7 components whose levels and code-blocks differ.
        let mut spec = lossy(base());
        spec.component_transform = true;
        let mut coding = component_coding(1, true);
        coding.code_block_exponents = (2, 2);
        spec.component_coding = vec![(2, coding), (3, component_coding(2, false))];
        assert_mixed_round_trip(&spec, &[(8, false); 4], &[3]);
    }

    #[test]
    fn tile_component_coding_follows_header_precedence() {
        let mut spec = tiled(base(), (20, 16));
        spec.image_origin = (1, 2);
        spec.component_coding = vec![(1, component_coding(2, false))];

        // Tile 0: a tile COC and QCC for component 1 override its main COC
        // and QCC (A.6.2, A.6.5).
        let mut lossy_tile = component_coding(2, true);
        lossy_tile.quantisation = SyntheticQuantisation::Derived;
        let mut tile_coc = SyntheticTileOverride::new(0, base());
        tile_coc.component_coding = vec![(1, lossy_tile)];

        // Tile 1: a tile COD overrides the main COC of component 1, while
        // its main QCC still applies, truncated to the tile's fewer levels.
        let mut tile_cod = SyntheticTileOverride::new(1, override_coding(1));
        tile_cod.cod = true;

        // Tile 2: a tile COC for component 0 alone.
        let mut single = SyntheticTileOverride::new(2, base());
        single.component_coding = vec![(0, component_coding(4, false))];

        spec.tile_overrides = vec![tile_coc, tile_cod, single];
        assert_mixed_round_trip(&spec, &[(8, false), (9, true), (7, false)], &[0, 2]);
    }

    #[test]
    fn component_transform_requires_one_wavelet_on_components_zero_to_two() {
        let mut spec = base();
        spec.component_transform = true;
        let bytes = encode(&spec, &components(&spec, &[(8, false); 3]));
        // A main COC moves component 1 to the 9-7 transform under the RCT
        // (G.2, G.3).
        let coc = [
            0xff, 0x53, 0x00, 0x09, 0x01, 0x00, 0x03, 0x01, 0x00, 0x00, 0x00,
        ];
        let mixed = insert_main_header(&bytes, &coc);
        let codestream = parse(&mixed).unwrap();
        for result in [
            admit_general_part1(&codestream),
            admit_general_part1_codestream(&mixed, &codestream),
        ] {
            assert!(matches!(
                result,
                Err(CodestreamError::InvalidMarker {
                    marker: Some(Marker::Coc),
                    ..
                })
            ));
        }
        assert!(decode_general_part1(&mixed, None, None).is_err());
    }

    fn roi(tile: Option<u16>, component: usize, shift: u8) -> SyntheticRoi {
        SyntheticRoi {
            tile,
            component,
            shift,
        }
    }

    #[test]
    fn maxshift_regions_round_trip_for_both_transforms() {
        for progression in [ProgressionOrder::Lrcp, ProgressionOrder::Rpcl] {
            let mut spec = base();
            spec.progression = progression;
            spec.rois = vec![roi(None, 0, 12), roi(None, 2, 13)];
            assert_round_trip(&spec, &[(8, false), (8, false), (8, true)]);
        }

        let mut spec = lossy(base());
        spec.rois = vec![roi(None, 1, 15)];
        assert_round_trip(&spec, &[(8, false), (8, false)]);

        // Under a component transform, with per-component coding and code-block
        // styles that terminate passes.
        let mut spec = base();
        spec.component_transform = true;
        spec.code_block_style = BYPASS | TERMALL | RESET;
        spec.component_coding = vec![(3, component_coding(1, false))];
        spec.rois = vec![roi(None, 1, 13), roi(None, 3, 10)];
        assert_round_trip(&spec, &[(8, false); 4]);

        let mut spec = lossy(base());
        spec.component_transform = true;
        spec.rois = vec![roi(None, 0, 15)];
        assert_round_trip(&spec, &[(8, false); 3]);
    }

    #[test]
    fn tile_maxshift_overrides_the_main_header_per_component() {
        let mut spec = tiled(base(), (20, 16));
        spec.image_origin = (3, 1);
        spec.tile_parts = 2;
        spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        spec.rois = vec![
            roi(None, 0, 12),
            roi(Some(1), 0, 14),
            roi(Some(2), 1, 11),
            roi(Some(3), 0, 13),
            roi(Some(3), 1, 12),
        ];
        assert_round_trip(&spec, &[(8, false), (9, true)]);

        // Truncating layers keeps realignment well defined.
        let originals = components(&spec, &[(8, false), (9, true)]);
        let bytes = encode(&spec, &originals);
        let decoded = decode_general_part1(&bytes, None, Some(1)).unwrap();
        assert_eq!(decoded.components.len(), 2);
    }

    #[test]
    fn irreversible_maxshift_realignment_rescales_the_reconstruction_offset() {
        // Doubled half-step values 2|q| + 2^p with s = 2: background 3 fully
        // decoded; region magnitudes 12 fully decoded, 8 decoded to plane 3
        // and 12 decoded to plane 2; and a negative region value.
        let mut values = [7, 25, 24, 28, -25, 0];
        realign_irreversible_maxshift_coefficients(&mut values, 2).unwrap();
        assert_eq!(values, [7, 7, 6, 7, -7, 0]);
        let mut unchanged = [7, 25, -3];
        realign_irreversible_maxshift_coefficients(&mut unchanged, 0).unwrap();
        assert_eq!(unchanged, [7, 25, -3]);
    }

    fn insert_tile_part_header(bytes: &[u8], ordinal: usize, segment: &[u8]) -> Vec<u8> {
        let sot = sot_offsets(bytes)[ordinal];
        let mut out = [&bytes[..sot + 12], segment, &bytes[sot + 12..]].concat();
        let length = u32::from_be_bytes(out[sot + 6..sot + 10].try_into().unwrap());
        out[sot + 6..sot + 10].copy_from_slice(&(length + segment.len() as u32).to_be_bytes());
        out
    }

    #[test]
    fn malformed_and_unsupported_rgn_segments_are_refused() {
        let mut spec = base();
        spec.tile_parts = 2;
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        let rgn =
            |component: u8, style: u8, shift: u8| [0xff, 0x5e, 0x00, 0x05, component, style, shift];
        let invalid_rgn = |bytes: &[u8]| {
            let codestream = parse(bytes).unwrap();
            assert!(!is_general_part1_codestream(bytes, &codestream));
            assert!(matches!(
                decode_general_part1(bytes, None, None),
                Err(CodestreamError::InvalidMarker {
                    marker: Some(Marker::Rgn),
                    ..
                })
            ));
        };

        // Part 1 defines only Srgn = 0.
        let styled = insert_main_header(&bytes, &rgn(0, 1, 4));
        assert!(matches!(
            decode_general_part1(&styled, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::MarkerSegment,
                marker: Some(Marker::Rgn),
                ..
            })
        ));
        // A shift that takes a sub-band past the classic coefficient store.
        let deep = insert_main_header(&bytes, &rgn(1, 0, 40));
        assert!(!is_general_part1_codestream(&deep, &parse(&deep).unwrap()));
        assert!(matches!(
            decode_general_part1(&deep, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::Tier1Decode,
                marker: Some(Marker::Rgn),
                ..
            })
        ));
        // A component outside SIZ, a repeated component in one header and
        // an RGN after the first tile-part of its tile (A.6.3).
        invalid_rgn(&insert_main_header(&bytes, &rgn(2, 0, 4)));
        invalid_rgn(&insert_main_header(
            &bytes,
            &[rgn(0, 0, 4), rgn(0, 0, 5)].concat(),
        ));
        invalid_rgn(&insert_tile_part_header(
            &bytes,
            0,
            &[rgn(1, 0, 4), rgn(1, 0, 4)].concat(),
        ));
        invalid_rgn(&insert_tile_part_header(&bytes, 1, &rgn(0, 0, 4)));

        // One main and one tile RGN for the same component are a valid
        // override.
        let both =
            insert_tile_part_header(&insert_main_header(&bytes, &rgn(0, 0, 4)), 0, &rgn(0, 0, 6));
        assert!(is_general_part1_codestream(&both, &parse(&both).unwrap()));
    }

    #[test]
    fn spatial_progressions_need_power_of_two_separations() {
        // B.12.1.3 and B.12.1.4 hold RPCL and PCRL to power-of-two
        // separations; CPRL (B.12.1.5) has no such restriction.
        let mut spec = base();
        spec.sampling = vec![(1, 1), (3, 1), (1, 5)];
        for progression in [ProgressionOrder::Rpcl, ProgressionOrder::Pcrl] {
            spec.progression = progression;
            let bytes = encode(&spec, &components(&spec, &[(8, false); 3]));
            let codestream = parse(&bytes).unwrap();
            assert!(!is_general_part1_profile(&codestream));
            assert!(!is_general_part1_codestream(&bytes, &codestream));
            assert!(matches!(
                decode_general_part1(&bytes, None, None),
                Err(CodestreamError::InvalidMarker {
                    marker: Some(Marker::Poc),
                    ..
                })
            ));
        }
        spec.progression = ProgressionOrder::Cprl;
        assert_round_trip(&spec, &[(8, false); 3]);
        spec.component_coding = vec![(1, component_coding(1, false))];
        assert_round_trip(&spec, &[(8, false); 3]);

        // A POC volume restricts the rule to the components it covers.
        spec.pocs = vec![
            poc_volume((0, 0), (3, 4, 1), ProgressionOrder::Rpcl),
            poc_volume((0, 1), (3, 4, 3), ProgressionOrder::Cprl),
        ];
        assert_round_trip(&spec, &[(8, false); 3]);
        let codestream_bytes = encode(&spec, &components(&spec, &[(8, false); 3]));
        let codestream = parse(&codestream_bytes).unwrap();
        // Header-only admission cannot read POC volumes over these
        // separations.
        assert!(matches!(
            admit_general_part1(&codestream),
            Err(CodestreamError::Unsupported {
                marker: Some(Marker::Poc),
                ..
            })
        ));
        spec.pocs[1].progression = ProgressionOrder::Pcrl;
        let bytes = encode(&spec, &components(&spec, &[(8, false); 3]));
        assert!(!is_general_part1_codestream(
            &bytes,
            &parse(&bytes).unwrap()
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
                        tile_component_placement(&codestream, rect, component, 0)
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

        // Unequal precision decodes under the reversible transform up to 16
        // bits.
        for (irreversible, precision, admitted) in [
            (false, 9, true),
            (false, 16, true),
            (false, 17, false),
            (true, 9, false),
        ] {
            let mut spec = base();
            spec.irreversible = irreversible;
            let bytes = encode(
                &spec,
                &components(&spec, &[(8, false), (8, false), (precision, false)]),
            );
            let mut transformed = bytes.clone();
            transformed[first_marker(&bytes, 0xff52) + 8] = 1;
            let decoded = decode_general_part1(&transformed, None, None);
            if admitted {
                assert_eq!(decoded.unwrap().components.len(), 3, "{precision}");
            } else {
                assert!(
                    matches!(decoded, Err(CodestreamError::InvalidMarker { .. })),
                    "{irreversible} {precision}"
                );
            }
        }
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

    fn assert_zero_plane_contribution_rejected<T: core::fmt::Debug>(result: Result<T>) {
        assert!(
            matches!(
                result,
                Err(CodestreamError::InvalidMarker {
                    marker: Some(Marker::Sod),
                    message: "a code-block contribution needs a magnitude bit-plane before Maxshift",
                    ..
                })
            ),
            "{result:?}"
        );
    }

    #[test]
    fn reversible_ht_uses_the_declared_guards_to_validate_zero_planes() {
        let packets = |bytes: &[u8]| {
            let parsed = parse(bytes).unwrap();
            parse_default_precinct_lrcp_packets(
                bytes,
                &parsed,
                tile_rects(&parsed).unwrap()[0],
                tile_payload(bytes, &parsed.tiles[0]).unwrap(),
            )
        };
        for sample in [128, 129] {
            let mut bytes = encode_htj2k_grayscale_u8_one_decomp(GrayscaleU8Encode {
                width: 2,
                height: 2,
                samples: &[sample; 4],
                stride_bytes: 2,
            })
            .unwrap();
            let qcd = find_marker(&bytes, 0, Marker::Qcd).unwrap();
            assert_eq!(bytes[qcd + 4], 1 << 5);
            if sample == 129 {
                // One LL plane, represented as exponent plus one in the
                // public HT packet result, even when the guard count changes.
                assert_eq!(packets(&bytes).unwrap()[0].available_bitplanes, 2);
                bytes[qcd + 4] = 2 << 5;
                bytes[qcd + 5] = 0;
                assert_eq!(packets(&bytes).unwrap()[0].available_bitplanes, 1);
                let decoded = decode_general_part1(&bytes, None, None).unwrap();
                assert_eq!(decoded.components[0].samples, [129; 4]);
            }
            for (guards, exponent) in [(1, 0), (0, 1)] {
                bytes[qcd + 4] = guards << 5;
                bytes[qcd + 5] = exponent << 3;
                let result = decode_general_part1(&bytes, None, None);
                if sample == 128 {
                    assert_eq!(result.unwrap().components[0].samples, [128; 4]);
                    assert!(packets(&bytes).unwrap().is_empty());
                } else {
                    assert_zero_plane_contribution_rejected(result);
                    assert_zero_plane_contribution_rejected(packets(&bytes));
                }
            }
            bytes[qcd + 4] = 0;
            bytes[qcd + 5] = 0;
            assert!(matches!(
                parse(&bytes),
                Err(CodestreamError::InvalidMarker {
                    marker: Some(Marker::Qcd),
                    offset: Some(offset),
                    message: ResolvedStep::NO_MAGNITUDE_PLANES,
                }) if offset == qcd
            ));
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn reversible_ht_checks_zero_planes_before_bounded_header_admission() {
        let mut bytes = encode_htj2k_high_component_test_fixture(3, 5, 4).unwrap();
        assert!(admit_htj2k_high_component_decode(&bytes).unwrap());
        // The last component has Maxshift and one guard bit. Its LL
        // contribution needs a plane even though the component is discarded.
        let parsed = parse(&bytes).unwrap();
        let qcc = parsed
            .markers
            .iter()
            .rfind(|m| m.marker == Marker::Qcc)
            .unwrap()
            .data_offset;
        assert_eq!(bytes[qcc..qcc + 2], [3, 1 << 5]);
        bytes[qcc + 2] = 0;
        assert_zero_plane_contribution_rejected(admit_htj2k_high_component_decode(&bytes));
    }

    #[test]
    fn expounded_zero_plane_hh_accepts_only_empty_blocks() {
        use crate::general_encode::{
            GeneralEncodeBlockCoder::{Classic, HighThroughput, Mixed},
            GeneralEncodeComponent, GeneralEncodeHtPasses, GeneralEncodeImage,
            GeneralEncodeOptions,
            GeneralEncodeQuantization::ScalarExpounded,
            GeneralEncodeStep,
        };

        // Stripes have LL and HL data in the same component as the empty HH
        // band. The checkerboard also has HH data. Keep QCD for component 0.
        let stripes: [u8; 64] = core::array::from_fn(|i| if i % 2 == 0 { 80 } else { 192 });
        let checks: [u8; 64] = core::array::from_fn(|i| stripes[(i + i / 8) % 2]);
        let defaults = [GeneralEncodeStep::new(12, 0).unwrap(); 4];
        let mut steps = defaults;
        steps[3] = GeneralEncodeStep::new(12, 403).unwrap();
        let cleanup = GeneralEncodeHtPasses::Cleanup;
        for coder in [Classic, HighThroughput(cleanup), Mixed(cleanup)] {
            let options = GeneralEncodeOptions::default()
                .with_decomposition_levels(1)
                .with_block_coder(coder);
            for (samples, coded_hh) in [(&stripes, false), (&checks, true)] {
                let components = [
                    GeneralEncodeComponent::new(8, false, &checks, 8)
                        .with_quantization(ScalarExpounded(&defaults)),
                    GeneralEncodeComponent::new(8, false, samples, 8)
                        .with_quantization(ScalarExpounded(&steps))
                        .with_guard_bits(1),
                ];
                let input =
                    general_encode::encode(&GeneralEncodeImage::new(8, 8, &components), &options)
                        .unwrap();
                let expected = decode_general_part1(&input, None, None).unwrap();
                assert_eq!(expected.components[0].samples, checks);
                assert_eq!(expected.components[1].samples, *samples);

                // Change only component 1's HH exponent. Keep one guard bit
                // and the mantissa 403 in its scalar-expounded QCC.
                let qcc = find_marker(&input, 0, Marker::Qcc).unwrap();
                assert_eq!(input[qcc + 4..qcc + 6], [1, 0x22]);
                let mut zero = input.clone();
                zero[qcc + 12..qcc + 14].copy_from_slice(&403_u16.to_be_bytes());
                let parsed = parse(&zero).unwrap();
                let quantization = parse_component_quantization(&zero, &parsed, 4).unwrap();
                assert_eq!(quantization[1].steps[3].exponent, 0);
                assert_eq!(quantization[1].steps[3].mantissa, 403);

                // In the single high-resolution precinct, a QPC can either
                // remove the HH planes or restore them over a zero-plane QCC.
                let override_hh = |stream: &[u8], steps: &[u8]| {
                    let mut payload = vec![1, 1, 0, 0x22];
                    payload.extend_from_slice(&steps[qcc + 8..qcc + 14]);
                    crate::part2::precinct_quantiser::tests::with_precincts(
                        stream,
                        &[(crate::part2_fixture::QPC, payload)],
                        &[],
                    )
                };
                let precinct = override_hh(&input, &zero);
                let restored = override_hh(&zero, &input);
                let check = |result: Result<DecodedImage>, reject| {
                    if reject {
                        assert_zero_plane_contribution_rejected(result);
                    } else {
                        assert_eq!(result.unwrap(), expected);
                    }
                };
                check(decode_general_part1(&zero, None, None), coded_hh);
                for (stream, reject) in
                    [(&zero, coded_hh), (&precinct, coded_hh), (&restored, false)]
                {
                    let source = GeneralPart1Source::open(
                        source::SliceSource::new(stream),
                        Part1SourceIndexLimits::default(),
                    )
                    .unwrap();
                    for _ in 0..2 {
                        check(
                            source
                                .decode(
                                    GeneralPart1Request::default(),
                                    GeneralPart1Control::default(),
                                )
                                .map(Option::unwrap),
                            reject,
                        );
                    }
                }

                // Even an empty HH cannot make a negative count valid.
                zero[qcc + 5] = 2;
                assert!(matches!(
                    parse(&zero),
                    Err(CodestreamError::InvalidMarker {
                        marker: Some(Marker::Qcc),
                        offset: Some(offset),
                        message: ResolvedStep::NO_MAGNITUDE_PLANES,
                    }) if offset == qcc
                ));
            }
        }
    }

    fn irreversible_cod(levels: u8) -> [u8; 14] {
        [0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, levels, 4, 4, 0, 0]
    }

    /// One unsigned component, one row and a single tile.
    fn step_codestream(width: u8, levels: u8, main: &[u8], tile: &[u8], packets: &[u8]) -> Vec<u8> {
        let length = u8::try_from(14 + tile.len() + packets.len()).unwrap();
        let mut bytes = Vec::new();
        #[rustfmt::skip]
        bytes.extend([
            0xff, 0x4f,
            0xff, 0x51, 0, 41, 0, 0,
            0, 0, 0, width, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, width, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 1, 7, 1, 1,
        ]);
        bytes.extend(irreversible_cod(levels));
        bytes.extend(main);
        bytes.extend([0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, length, 0, 1]);
        bytes.extend(tile);
        bytes.extend([0xff, 0x93]);
        bytes.extend(packets);
        bytes.extend([0xff, 0xd9]);
        bytes
    }

    fn derived_step_codestream(tile_levels: Option<u8>) -> Vec<u8> {
        let qcd = [0xff, 0x5c, 0, 5, (1 << 5) | 1, 5 << 3, 0];
        let tile = tile_levels.map(irreversible_cod);
        let packets = vec![0; 1 + usize::from(tile_levels.unwrap_or(1))];
        step_codestream(1, 1, &qcd, tile.as_slice().as_flattened(), &packets)
    }

    #[test]
    fn derived_steps_use_only_effective_levels_and_guard_bits() {
        let qcd = |guards: u8| [0xff, 0x5c, 0, 5, (guards << 5) | 1, 0, 0];
        let qcc = |guards: u8| [0xff, 0x5d, 0, 6, 0, (guards << 5) | 1, 0, 0];
        let check = |levels, main: &[u8], tile: &[u8], effective, admitted| {
            let packets = vec![0; 1 + effective];
            let input = step_codestream(1, levels, main, tile, &packets);
            let result = decode_general_part1(&input, None, None);
            if admitted {
                assert_eq!(result.unwrap().components[0].samples, [128]);
            } else {
                // An impossible magnitude count is a header error even when
                // the request would otherwise fall back to another route.
                assert!(matches!(
                    parse(&input),
                    Err(CodestreamError::InvalidMarker {
                        offset: Some(_),
                        marker: Some(Marker::Qcd | Marker::Qcc),
                        ..
                    })
                ));
                assert!(
                    matches!(result, Err(CodestreamError::InvalidMarker { .. })),
                    "{result:?}"
                );
            }
        };
        // At two levels the finest exponent is -1. At seven it is -6,
        // the lowest that leaves a non-negative magnitude bit-plane count
        // (M_b = 0) with seven guards.
        for (levels, guards, admitted) in [
            (0, 0, false),
            (0, 1, true),
            (0, 2, true),
            (1, 2, true),
            (2, 2, true),
            (2, 1, false),
            (7, 7, true),
            (8, 7, false),
            (32, 7, false),
        ] {
            check(levels, &qcd(guards), &[], usize::from(levels), admitted);
        }
        // RGN applies only after the signed count is known to be valid.
        let rgn = [0xff, 0x5e, 0, 5, 0, 0, 1];
        check(2, &qcd(2), &rgn, 2, true);
        check(2, &qcd(1), &rgn, 2, false);
        check(2, &qcd(1), &irreversible_cod(1), 1, true);
        check(1, &qcd(1), &irreversible_cod(2), 2, false);
        check(1, &qcd(2), &irreversible_cod(2), 2, true);
        let coc = |levels| [0xff, 0x53, 0, 9, 0, 0, levels, 4, 4, 0, 0];
        check(1, &[coc(2).as_slice(), &qcd(1)].concat(), &[], 2, false);
        check(2, &qcd(1), &coc(1), 1, true);
        let main = [qcd(1).as_slice(), &qcc(2)].concat();
        check(2, &main, &[], 2, true);
        // Even the LL step of a fully overridden default is unused.
        check(2, &[qcd(0).as_slice(), &qcc(2)].concat(), &[], 2, true);
        let non_negative = [0xff, 0x5d, 0, 6, 0, 0x41, 8, 0];
        let overridden = step_codestream(
            1,
            2,
            &[qcd(3).as_slice(), &non_negative].concat(),
            &[],
            &[0; 3],
        );
        let parsed = parse(&overridden).unwrap();
        let components = parse_component_quantization(&overridden, &parsed, 7).unwrap();
        assert_eq!(components[0].steps[6].exponent, 0);

        check(2, &main, &qcd(1), 2, false);
        check(2, &main, &qcc(1), 2, false);
        check(2, &main, &[qcd(1).as_slice(), &qcc(2)].concat(), 2, true);
    }

    #[test]
    fn derived_step_below_zero_reconstructs_the_finest_band() {
        let mut data = Vec::new();
        let block = tier1::encode_baseline_code_block(
            &[0, 1, 0, 0],
            tier1::CodeBlockEncodeSpec {
                dimensions: tier1::CodeBlockDimensions::new(4, 1).unwrap(),
                subband: tier1::Subband::HighLow,
                available_bitplanes: 1,
                code_block_style: 0,
            },
            &mut data,
        )
        .unwrap();
        assert_eq!(block.pass_count, 1);
        assert!(data.len() < 8);
        // Empty LL and coarse packets, then one included HL block with
        // no missing planes, one coding pass and a three-bit length.
        let mut packets = vec![0, 0, 0xe0 | data.len() as u8];
        packets.extend(data);
        let decode = |main: &[u8]| {
            let bytes = step_codestream(8, 2, main, &[], &packets);
            decode_general_part1(&bytes, None, None)
                .unwrap()
                .components
                .remove(0)
                .samples
        };
        // A single pass at exponent -1 and M_b = 1 has the same midpoint
        // as the first of two planes at exponent 0 and M_b = 2.
        let mut explicit = vec![0xff, 0x5c, 0, 17, 0x62];
        explicit.extend([0x02, 0x00].repeat(7));
        let expected = decode(&explicit);
        assert_eq!(expected, [193, 29, 0, 255, 0, 0, 160, 231]);
        let derived = [0xff, 0x5c, 0, 5, 0x61, 0x02, 0x00];
        assert_eq!(decode(&derived), expected);
        let input = step_codestream(8, 2, &derived, &[], &packets);
        // A shift adds coding positions, but with two guards the finest
        // band has no magnitude bit to realign. The same pass is impossible.
        let zero = [0xff, 0x5c, 0, 5, 0x41, 0x02, 0x00];
        let rgn = [0xff, 0x5e, 0, 5, 0, 0, 1];
        let impossible = step_codestream(8, 2, &zero, &rgn, &packets);
        assert_zero_plane_contribution_rejected(decode_general_part1(&impossible, None, None));
        // A classic pass still needs a plane if its length field is zero.
        let empty_pass = step_codestream(8, 2, &zero, &[], &[0, 0, 0xe0]);
        assert_zero_plane_contribution_rejected(decode_general_part1(&empty_pass, None, None));
        // Skip one plane in the packet. With an RGN shift of one the
        // coefficient is background. Clamping the exponent to zero would
        // add a plane and incorrectly move it across the ROI threshold.
        packets[2] = 0xd0 | (packets[2] & 7) >> 1;
        packets.insert(3, (block.byte_len as u8 & 1) << 7);
        let shifted = step_codestream(8, 2, &derived, &rgn, &packets);
        let result = decode_general_part1(&shifted, None, None).unwrap();
        assert_eq!(result.components[0].samples, expected);
        // The same step in a tile QCC, on a tile whose COD adds a
        // level. The second positioned read can reuse the packet plan.
        let qcc = [0xff, 0x5d, 0, 6, 0, 0x61, 0x02, 0];
        let tile = [irreversible_cod(2).as_slice(), &qcc, &rgn].concat();
        let overridden = step_codestream(8, 1, &[0xff, 0x5c, 0, 5, 0x41, 8, 0], &tile, &packets);
        // Now give just the finest precinct the derived step. Its
        // signed exponent must survive in the plan alongside its quantiser.
        let qpd = (crate::part2_fixture::QPD, vec![2, 0, 0x61, 0x02, 0]);
        let precinct = crate::part2::precinct_quantiser::tests::with_precincts(
            &step_codestream(8, 2, &explicit, &rgn, &packets),
            &[qpd],
            &[],
        );
        for stream in [&overridden, &precinct] {
            let source = GeneralPart1Source::open(
                source::SliceSource::new(stream),
                Part1SourceIndexLimits::default(),
            )
            .unwrap();
            for _ in 0..2 {
                let result = source
                    .decode(
                        GeneralPart1Request::default(),
                        GeneralPart1Control::default(),
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(result.components[0].samples, expected);
            }
        }
        // Without RGN the code-block would have no plane left to code.
        let extra = step_codestream(8, 2, &derived, &[], &packets);
        assert!(decode_general_part1(&extra, None, None).is_err());
        let parsed = parse(&input).unwrap();
        assert!(matches!(
            parse_component_quantization(&input, &parsed, 7),
            Err(CodestreamError::Unsupported { .. })
        ));
    }

    /// With one guard bit and an LL exponent of five, a tile COD that
    /// raises the number of levels to six leaves zero planes in its finest
    /// bands. Another level makes the count negative (E-2 and E-5).
    #[test]
    fn a_tile_cod_cannot_take_a_derived_step_below_zero_bitplanes() {
        for tile_levels in [None, Some(0), Some(1), Some(4), Some(5), Some(6)] {
            let decoded =
                decode_general_part1(&derived_step_codestream(tile_levels), None, None).unwrap();
            assert_eq!(decoded.components[0].samples, [128], "{tile_levels:?}");
        }
        for tile_levels in [7, 8, 32] {
            let refused =
                decode_general_part1(&derived_step_codestream(Some(tile_levels)), None, None);
            assert!(
                matches!(refused, Err(CodestreamError::InvalidMarker { .. })),
                "{tile_levels}: {refused:?}"
            );
        }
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
        // Each tile must contain at least one tile-part (B.11, p. 95), so a
        // missing tile is invalid, and the parser refuses it.
        let missing = [&bytes[..sots[0]], &bytes[sots[2]..]].concat();
        match decode_general_part1(&missing, None, None) {
            Err(CodestreamError::InvalidMarker {
                marker: Some(Marker::Sot),
                ..
            }) => {}
            other => panic!("expected an invalid SOT sequence, got {other:?}"),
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

    fn marker_count(bytes: &[u8], marker: Marker) -> usize {
        parse(bytes)
            .unwrap()
            .markers
            .iter()
            .filter(|segment| segment.marker == marker)
            .count()
    }

    #[test]
    fn poc_volumes_already_scheduled_by_earlier_volumes_are_skipped() {
        // A POC segment may describe more volumes than the codestream holds
        // (B.12.3), so a volume whose packets earlier volumes have all
        // scheduled contributes none, whether it comes last or between two
        // volumes that do.
        for pocs in [
            vec![
                volume(3, 4, 2, ProgressionOrder::Lrcp),
                volume(2, 3, 2, ProgressionOrder::Rpcl),
            ],
            vec![
                volume(1, 4, 2, ProgressionOrder::Lrcp),
                volume(1, 2, 1, ProgressionOrder::Cprl),
                volume(3, 4, 2, ProgressionOrder::Pcrl),
            ],
        ] {
            for irreversible in [false, true] {
                let mut spec = base();
                spec.irreversible = irreversible;
                spec.pocs = pocs.clone();
                assert_round_trip(&spec, &[(8, false), (10, true)]);
            }
        }
    }

    #[test]
    fn packed_headers_ahead_of_their_packet_bodies_round_trip() {
        // PPT segments may sit in an earlier tile-part header than the
        // packets they describe (A.7.5): the first tile-part of each tile
        // here carries the headers of every packet in the tile.
        for order in [
            SyntheticTilePartOrder::TileMajor,
            SyntheticTilePartOrder::Interleaved,
        ] {
            for (sop, eph) in [(false, false), (true, true)] {
                let mut spec = tiled(base(), (16, 16));
                spec.packet_headers = SyntheticPacketHeaders::Ppt;
                spec.ppt_in_first_tile_part = true;
                spec.tile_parts = 3;
                spec.tile_part_order = order;
                spec.sop = sop;
                spec.eph = eph;
                let bytes = assert_round_trip(&spec, &[(8, false), (8, true)]);
                let sots = sot_offsets(&bytes);
                let codestream = parse(&bytes).unwrap();
                let ppts = codestream
                    .markers
                    .iter()
                    .filter(|segment| segment.marker == Marker::Ppt)
                    .map(|segment| segment.offset)
                    .collect::<Vec<_>>();
                assert!(ppts.len() >= spec.tile_grid_count());
                for offset in ppts {
                    let sot = sots.iter().rev().find(|sot| **sot < offset).unwrap();
                    assert_eq!(bytes[sot + 10], 0, "PPT outside a first tile-part");
                }
            }
        }
    }

    /// Two tiles of three tile-parts, one for each component's packets, whose
    /// headers are in PPT segments. Each tile-part but the first of a tile
    /// says in a POC segment which component is next.
    fn component_tile_parts(headers_first: bool) -> SyntheticSpec {
        let mut spec = tiled(base(), (20, 32));
        spec.packet_headers = SyntheticPacketHeaders::Ppt;
        spec.ppt_in_first_tile_part = headers_first;
        spec.tile_overrides = (0..2)
            .map(|tile| {
                let mut entry = SyntheticTileOverride::new(tile, base());
                entry.poc_segments = [
                    ProgressionOrder::Lrcp,
                    ProgressionOrder::Rpcl,
                    ProgressionOrder::Rlcp,
                ]
                .into_iter()
                .zip(1..)
                .map(|(order, component_end)| vec![volume(3, 4, component_end, order)])
                .collect();
                entry
            })
            .collect();
        spec
    }

    /// Components of [`component_tile_parts`], mid-grey where not in `noise`,
    /// so that their packets have no data.
    fn components_with_noise_in(spec: &SyntheticSpec, noise: [bool; 3]) -> Vec<SyntheticComponent> {
        let mut planes = components(spec, &[(8, false); 3]);
        for (plane, _) in planes.iter_mut().zip(noise).filter(|(_, noise)| !noise) {
            plane.samples.fill(128);
        }
        planes
    }

    /// Where each tile-part's SOT, data and end are.
    fn tile_part_ranges(bytes: &[u8]) -> Vec<(usize, core::ops::Range<usize>)> {
        sot_offsets(bytes)
            .into_iter()
            .map(|sot| {
                let length = u32::from_be_bytes(bytes[sot + 6..sot + 10].try_into().unwrap());
                let sod = sot
                    + bytes[sot..]
                        .windows(2)
                        .position(|pair| pair == [0xff, 0x93])
                        .unwrap();
                (sot, sod + 2..sot + length as usize)
            })
            .collect()
    }

    /// Take the data of a tile-part away, and return it.
    fn take_tile_part_data(bytes: &mut Vec<u8>, tile_part: usize) -> Vec<u8> {
        let (sot, data) = tile_part_ranges(bytes)[tile_part].clone();
        let length = (data.start - sot) as u32;
        bytes[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
        bytes.drain(data).collect()
    }

    #[test]
    fn packed_headers_ahead_of_progression_changes_without_data_round_trip() {
        // The headers of every packet may come in the first tile-part (A.7.5,
        // page 60), and a progression change in the last tile-part that comes
        // before the packets it describes (A.6.6, page 54). Packets without
        // data belong to that tile-part though nothing of theirs is in it.
        for headers_first in [false, true] {
            for noise in 0..8 {
                let noise = [noise & 1 != 0, noise & 2 != 0, noise & 4 != 0];
                for order in [
                    SyntheticTilePartOrder::TileMajor,
                    SyntheticTilePartOrder::Interleaved,
                ] {
                    for lengths in [SyntheticPacketLengths::None, SyntheticPacketLengths::Plt] {
                        let mut spec = component_tile_parts(headers_first);
                        spec.tile_part_order = order;
                        spec.packet_lengths = lengths;
                        let planes = components_with_noise_in(&spec, noise);
                        let bytes = encode(&spec, &planes);
                        for (part, (_, data)) in tile_part_ranges(&bytes).iter().enumerate() {
                            let component = match order {
                                SyntheticTilePartOrder::TileMajor => part % 3,
                                SyntheticTilePartOrder::Interleaved => part / 2,
                            };
                            assert_eq!(!data.is_empty(), noise[component]);
                        }
                        let decoded = decode_general_part1(&bytes, None, None)
                            .unwrap_or_else(|error| panic!("{noise:?} {spec:?}: {error}"));
                        for (decoded, plane) in decoded.components.iter().zip(&planes) {
                            assert_matches(&spec, decoded, plane, &alloc::format!("{noise:?}"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn packet_data_ahead_of_its_progression_change_is_refused() {
        // Data does say which tile-part a packet is in: here, one before that
        // of the POC segment that schedules the packet.
        for headers_first in [false, true] {
            let spec = component_tile_parts(headers_first);
            let planes = components_with_noise_in(&spec, [true, false, true]);
            let mut bytes = encode(&spec, &planes);
            assert!(decode_general_part1(&bytes, None, None).is_ok());
            let data = take_tile_part_data(&mut bytes, 2);
            let (sot, first) = tile_part_ranges(&bytes)[0].clone();
            let length = (first.end + data.len() - sot) as u32;
            bytes[sot + 6..sot + 10].copy_from_slice(&length.to_be_bytes());
            bytes.splice(first.end..first.end, data);
            let marker = match decode_general_part1(&bytes, None, None) {
                Err(CodestreamError::InvalidMarker { marker, .. }) => marker,
                other => panic!("expected an invalid marker, got {other:?}"),
            };
            assert_eq!(marker, Some(Marker::Poc));
        }
    }

    #[test]
    fn missing_inline_packets_identify_the_exhausted_tile() {
        let spec = tiled(base(), (20, 32));
        let whole = encode(&spec, &components(&spec, &[(8, false)]));
        for tile in [0, 1] {
            let mut bytes = whole.clone();
            assert!(!take_tile_part_data(&mut bytes, tile).is_empty());
            assert!(parse(&bytes).is_ok());
            let error = decode_general_part1(&bytes, None, None).unwrap_err();
            assert_eq!(error.missing_packets_tile(), Some(tile as u16));
        }
    }

    #[test]
    fn packed_headers_of_missing_packet_data_fail_closed() {
        // Tile-parts whose data is gone, though the headers in PPT segments
        // still count on it, in the last tile-parts of the first tile and so
        // ahead of another tile's data, and in those of the last tile.
        for headers_first in [false, true] {
            let spec = component_tile_parts(headers_first);
            let planes = components_with_noise_in(&spec, [true; 3]);
            let whole = encode(&spec, &planes);
            assert!(decode_general_part1(&whole, None, None).is_ok());
            for gone in [&[2][..], &[1, 2], &[0, 1, 2], &[5], &[4, 5], &[3, 4, 5]] {
                let mut bytes = whole.clone();
                for tile_part in gone {
                    assert!(!take_tile_part_data(&mut bytes, *tile_part).is_empty());
                }
                assert!(
                    matches!(
                        decode_general_part1(&bytes, None, None),
                        Err(CodestreamError::TruncatedInput { .. })
                    ),
                    "{headers_first} {gone:?}"
                );
            }
        }
    }

    #[test]
    fn damaged_packed_headers_of_tile_parts_without_data_fail_closed() {
        for headers_first in [false, true] {
            for lengths in [SyntheticPacketLengths::None, SyntheticPacketLengths::Plt] {
                let mut spec = component_tile_parts(headers_first);
                spec.packet_lengths = lengths;
                let planes = components_with_noise_in(&spec, [true, false, false]);
                let whole = encode(&spec, &planes);
                assert!(decode_general_part1(&whole, None, None).is_ok());
                let segments: Vec<_> = parse(&whole)
                    .unwrap()
                    .markers
                    .iter()
                    .filter(|segment| segment.marker == Marker::Ppt)
                    .map(|segment| segment.offset)
                    .collect();
                for offset in segments {
                    let length = u16::from_be_bytes([whole[offset + 2], whole[offset + 3]]);
                    let end = offset + 2 + usize::from(length);
                    let sot = *sot_offsets(&whole)
                        .iter()
                        .rfind(|sot| **sot < offset)
                        .unwrap();
                    if headers_first || whole[sot + 10] != 0 {
                        // The last header is that of a packet without data: a
                        // bit that says it describes code-blocks, and then
                        // zeros, for it includes none of them. Include some.
                        assert_eq!(whole[end - 1] & 0x7f, 0);
                        let mut claimed = whole.clone();
                        claimed[end - 1] = 0xff;
                        assert!(decode_general_part1(&claimed, None, None).is_err());
                    }

                    // A segment one byte short has a header too few, and one
                    // a byte long has a header too many.
                    let part = u32::from_be_bytes(whole[sot + 6..sot + 10].try_into().unwrap());
                    let resized = |length: u16, part: u32| {
                        let mut bytes = whole.clone();
                        bytes[offset + 2..offset + 4].copy_from_slice(&length.to_be_bytes());
                        bytes[sot + 6..sot + 10].copy_from_slice(&part.to_be_bytes());
                        bytes
                    };
                    let mut short = resized(length - 1, part - 1);
                    short.remove(end - 1);
                    assert!(decode_general_part1(&short, None, None).is_err());
                    let mut long = resized(length + 1, part + 1);
                    long.insert(end, 0);
                    assert!(decode_general_part1(&long, None, None).is_err());

                    // Whatever one bit of the headers says, decoding returns.
                    for bit in 8 * (offset + 5)..8 * end {
                        let mut damaged = whole.clone();
                        damaged[bit / 8] ^= 0x80 >> (bit % 8);
                        let _ = decode_general_part1(&damaged, None, None);
                    }
                }
            }
        }
    }

    #[test]
    fn packet_length_markers_round_trip_across_tiles_and_tile_parts() {
        // PLM, PLT and TLM (A.7.1 to A.7.3) over a tile grid with
        // interleaved tile-parts: the walker checks every signalled length
        // against the packet it parses.
        for (index, lengths) in [
            SyntheticPacketLengths::Plm,
            SyntheticPacketLengths::Plt,
            SyntheticPacketLengths::Both,
        ]
        .into_iter()
        .enumerate()
        {
            for headers in [
                SyntheticPacketHeaders::InBitStream,
                SyntheticPacketHeaders::Ppm,
            ] {
                let mut spec = tiled(base(), (16, 16));
                spec.tile_parts = 2;
                spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
                spec.packet_lengths = lengths;
                spec.packet_headers = headers;
                spec.tlm = index != 1;
                spec.sop = index != 0;
                spec.eph = index == 2;
                let bytes = assert_round_trip(&spec, &[(8, false), (12, true)]);
                let parts = spec.tile_grid_count() * 2;
                let plm = matches!(
                    lengths,
                    SyntheticPacketLengths::Plm | SyntheticPacketLengths::Both
                );
                let plt = matches!(
                    lengths,
                    SyntheticPacketLengths::Plt | SyntheticPacketLengths::Both
                );
                assert_eq!(marker_count(&bytes, Marker::Plm), usize::from(plm));
                assert_eq!(
                    marker_count(&bytes, Marker::Plt),
                    if plt { parts } else { 0 }
                );
                assert_eq!(marker_count(&bytes, Marker::Tlm), usize::from(spec.tlm));

                // A signalled length one greater than its packet is refused.
                let marker = if plt { Marker::Plt } else { Marker::Plm };
                let offset = first_marker(&bytes, marker.code());
                // Lplt and Zplt, then Iplt; Lplm, Zplm and Nplm, then Iplm.
                let first = offset + if plt { 5 } else { 6 };
                assert!(bytes[first] < 0x7f);
                let mut damaged = bytes.clone();
                damaged[first] += 1;
                assert!(
                    decode_general_part1(&damaged, None, None).is_err(),
                    "{lengths:?} {headers:?}"
                );
            }
        }
    }

    #[test]
    fn packed_headers_resume_after_an_empty_middle_tile_part() {
        // One-column tiles at odd x hold no samples and no packets, so their
        // tile-parts have Nppm zero (A.7.4). Ending a PPM segment after such
        // a tile-part puts the next segment's first packet headers at a
        // boundary that follows an empty tile-part in the middle of the
        // stream.
        for order in [
            SyntheticTilePartOrder::TileMajor,
            SyntheticTilePartOrder::Interleaved,
        ] {
            let mut spec = tiled(SyntheticSpec::new(9, 6), (1, 4));
            spec.image_origin = (1, 1);
            spec.tile_origin = (1, 0);
            spec.decomposition_levels = 1;
            spec.layers = 2;
            spec.sampling = vec![(2, 1), (2, 2)];
            spec.packet_headers = SyntheticPacketHeaders::Ppm;
            spec.tile_parts = 2;
            spec.tile_part_order = order;
            let joined = assert_round_trip(&spec, &[(8, false), (9, true)]);
            spec.split_ppm_after_empty_tile_parts = true;
            let split = assert_round_trip(&spec, &[(8, false), (9, true)]);
            assert!(empty_tile_components(&split).contains(&2));
            assert!(
                marker_count(&split, Marker::Ppm) > marker_count(&joined, Marker::Ppm),
                "{order:?}"
            );
        }
    }

    #[test]
    fn empty_tile_components_at_separation_three_round_trip() {
        // A component with separation 3 has no samples in two-column tiles
        // at x in [1, 3) or [7, 9), nor in two-row tiles at y in [1, 3)
        // (B-12), through layer-, resolution- and component-major orders.
        for irreversible in [false, true] {
            for order in [
                ProgressionOrder::Lrcp,
                ProgressionOrder::Rlcp,
                ProgressionOrder::Cprl,
            ] {
                let mut spec = tiled(SyntheticSpec::new(10, 7), (2, 2));
                spec.irreversible = irreversible;
                spec.image_origin = (1, 1);
                spec.tile_origin = (1, 1);
                spec.decomposition_levels = 1;
                spec.layers = 2;
                spec.sampling = vec![(1, 1), (3, 3)];
                spec.progression = order;
                spec.sop = true;
                let bytes = assert_round_trip(&spec, &[(8, false), (8, true)]);
                let empty = empty_tile_components(&bytes);
                assert!(empty.contains(&1), "{empty:?}");
                assert!(empty.contains(&0), "{empty:?}");
            }
        }
    }

    /// The summed squared error of a decode of the first `layers` layers,
    /// after checking that every sample is in its component's range.
    fn truncated_layer_error(bytes: &[u8], originals: &[SyntheticComponent], layers: u16) -> u128 {
        let decoded = decode_general_part1(bytes, None, Some(layers)).unwrap();
        let mut error = 0_u128;
        for (decoded, original) in decoded.components.iter().zip(originals) {
            let bits = u32::from(original.bits_per_sample);
            let (low, high) = if original.signed {
                (-(1_i64 << (bits - 1)), (1_i64 << (bits - 1)) - 1)
            } else {
                (0, (1_i64 << bits) - 1)
            };
            let values = unpacked(original.bits_per_sample, original.signed, &decoded.samples);
            assert_eq!(values.len(), original.samples.len());
            for (value, expected) in values.iter().zip(&original.samples) {
                assert!((low..=high).contains(value), "{value} outside {bits} bits");
                error += (value - expected).unsigned_abs().pow(2) as u128;
            }
        }
        error
    }

    /// Decode every prefix of the layers and require the error to fall as
    /// layers are added, from a strictly lossy first layer to `last`.
    fn assert_layers_refine(spec: &SyntheticSpec, formats: &[(u8, bool)]) -> Vec<u128> {
        let originals = components(spec, formats);
        let bytes = encode(spec, &originals);
        let errors = (1..=spec.layers)
            .map(|layers| truncated_layer_error(&bytes, &originals, layers))
            .collect::<Vec<_>>();
        assert!(errors[0] > 0, "{spec:?}: {errors:?}");
        assert!(
            errors.windows(2).all(|pair| pair[1] <= pair[0]),
            "{spec:?}: {errors:?}"
        );
        assert!(errors[errors.len() - 1] < errors[0], "{spec:?}: {errors:?}");
        errors
    }

    #[test]
    fn truncated_layers_reconstruct_irreversible_and_maxshift_components() {
        // Decoding fewer layers keeps fewer coding passes (B.10.6), and each
        // dropped pass leaves a coarser coefficient: the 9-7 path and the
        // Maxshift region path both reconstruct in range, refining layer by
        // layer.
        let mut spec = lossy(base());
        spec.quantisation = SyntheticQuantisation::Expounded;
        assert_layers_refine(&spec, &[(8, false), (12, true)]);
        spec.component_transform = true;
        assert_layers_refine(&spec, &[(8, false); 3]);

        let mut spec = base();
        spec.rois = vec![roi(None, 0, 12), roi(None, 1, 9)];
        let errors = assert_layers_refine(&spec, &[(8, false), (8, true)]);
        assert_eq!(errors.last(), Some(&0));
        spec.rois = vec![roi(None, 1, 13)];
        spec.irreversible = true;
        assert_layers_refine(&spec, &[(8, false), (8, false)]);
    }

    #[test]
    fn wide_irreversible_components_from_26_to_31_bits_reconstruct() {
        // The five-bit exponent bounds the finest step of a sub-band with
        // gain g at 2^(bits + g - 31) (E-3), so the HH step reaches one at
        // 29 bits; two synthesis levels spread a half-step coefficient error
        // to a few steps, so from there the bound is twice the HH step, as
        // at 32 bits. With the exponent at 31, the 30 magnitude bit-planes
        // the coefficient store holds leave no guard bit (E-2).
        let mut spec = base();
        spec.decomposition_levels = 2;
        spec.irreversible = true;
        spec.quantisation = SyntheticQuantisation::Expounded;
        spec.guard_bits = 0;
        for bits in 26..=31_u8 {
            let tolerance = if bits < 29 { 1 } else { 1_i64 << (bits - 28) };
            for signed in [false, true] {
                let originals = wide_components(&spec, &[(bits, signed, bits.min(24))]);
                assert_wide_round_trip(&spec, &originals, tolerance);
            }
        }
    }

    #[test]
    fn irreversible_component_transform_beyond_20_bits_reconstructs() {
        // The irreversible component transform (G.3) combines three 9-7
        // components of the same precision in double precision. As above,
        // the widest exponents leave no guard bit.
        let mut spec = base();
        spec.decomposition_levels = 2;
        spec.irreversible = true;
        spec.quantisation = SyntheticQuantisation::Expounded;
        spec.component_transform = true;
        spec.guard_bits = 0;
        for (bits, tolerance) in [(21, 1), (24, 1), (28, 1)] {
            for signed in [false, true] {
                let ict = [(bits, signed, bits.min(24)); 3];
                assert_wide_round_trip(&spec, &wide_components(&spec, &ict), tolerance);
            }
        }
    }

    #[test]
    fn truncation_with_a_consistent_psot_fails_closed() {
        // Shortening a tile-part and its Psot together keeps the tile-part
        // sequence well formed (A.4.2), so only the packets betray the
        // loss: a body cut short or a packet missing is refused.
        for headers in [
            SyntheticPacketHeaders::InBitStream,
            SyntheticPacketHeaders::Ppt,
        ] {
            let mut spec = tiled(base(), (16, 16));
            spec.tile_parts = 2;
            spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
            spec.packet_headers = headers;
            spec.sop = headers == SyntheticPacketHeaders::InBitStream;
            let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
            let sots = sot_offsets(&bytes);
            for part in [0, sots.len() / 2, sots.len() - 1] {
                let start = sots[part];
                let end = sots.get(part + 1).copied().unwrap_or(bytes.len() - 2);
                let psot = u32::from_be_bytes(bytes[start + 6..start + 10].try_into().unwrap());
                assert_eq!(psot as usize, end - start);
                let sod = start
                    + bytes[start..end]
                        .windows(2)
                        .position(|pair| pair == [0xff, 0x93])
                        .unwrap();
                let body = end - sod - 2;
                for cut in [1, 2, body / 2, body] {
                    if cut == 0 || cut > body {
                        continue;
                    }
                    let mut shortened = [&bytes[..end - cut], &bytes[end..]].concat();
                    shortened[start + 6..start + 10]
                        .copy_from_slice(&(psot - cut as u32).to_be_bytes());
                    assert!(parse(&shortened).is_ok());
                    assert!(
                        decode_general_part1(&shortened, None, None).is_err(),
                        "{headers:?}: tile-part {part} cut by {cut}"
                    );
                }
            }
        }
    }

    #[test]
    fn corrupted_codestream_bytes_never_panic() {
        // Every byte of small codestreams is damaged in turn. Whatever the
        // outcome, decoding returns, and a decode that succeeds has the
        // codestream's geometry.
        let mut specs = Vec::new();
        let mut spec = SyntheticSpec::new(13, 9);
        spec.decomposition_levels = 2;
        spec.layers = 2;
        spec.code_block_exponents = (2, 2);
        specs.push(spec.clone());
        spec.sop = true;
        spec.eph = true;
        spec.irreversible = true;
        specs.push(spec.clone());
        let mut tiled_spec = tiled(spec.clone(), (8, 8));
        tiled_spec.irreversible = false;
        tiled_spec.tile_parts = 2;
        tiled_spec.packet_headers = SyntheticPacketHeaders::Ppm;
        tiled_spec.pocs = vec![
            volume(1, 3, 2, ProgressionOrder::Rpcl),
            volume(2, 3, 2, ProgressionOrder::Cprl),
        ];
        specs.push(tiled_spec);
        for spec in specs {
            let bytes = encode(&spec, &components(&spec, &[(8, false), (9, true)]));
            for position in 2..bytes.len() - 2 {
                for pattern in [0x01, 0x80, 0xff] {
                    let mut damaged = bytes.clone();
                    damaged[position] ^= pattern;
                    if let Ok(decoded) = decode_general_part1(&damaged, None, None) {
                        let codestream = parse(&damaged).unwrap();
                        assert_eq!(decoded.components.len(), 2);
                        for (decoded, component) in
                            decoded.components.iter().zip(&codestream.siz.components)
                        {
                            let samples = image_component_samples(&codestream.siz, component);
                            let bytes = usize::from(component.bits_per_sample.div_ceil(8));
                            assert_eq!(decoded.samples.len() as u64, samples * bytes as u64);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tile_style_resolution_matches_the_effective_header_state() {
        // The linear per-tile resolution agrees with the per-component
        // search of A.6.1, A.6.2, A.6.4 and A.6.5 across main and tile COD,
        // COC, QCD and QCC.
        let mut spec = tiled(base(), (16, 16));
        spec.component_qcc = true;
        spec.component_coding = vec![(1, component_coding(2, true))];
        let mut cod = SyntheticTileOverride::new(0, override_coding(1));
        cod.cod = true;
        cod.qcd = true;
        let mut coc = SyntheticTileOverride::new(1, override_coding(2));
        coc.coc = true;
        coc.qcc = true;
        let mut one = SyntheticTileOverride::new(2, base());
        one.component_coding = vec![(2, component_coding(1, true))];
        let mut both = SyntheticTileOverride::new(4, override_coding(2));
        both.cod = true;
        both.qcd = true;
        both.component_coding = vec![(0, component_coding(1, false))];
        spec.tile_overrides = vec![cod, coc, one, both];
        let bytes = assert_round_trip(&spec, &[(8, false); 3]);
        let codestream = parse(&bytes).unwrap();
        let headers = EffectiveProgressionHeaders::new(&bytes, &codestream).unwrap();
        let state = &headers.state;
        for tile in 0..spec.tile_grid_count() as u16 {
            let styles = tile_component_styles(state, 3, tile).unwrap();
            let declarations = tile_quantization_declarations(state, 3, tile).unwrap();
            for component in 0..3_u16 {
                let index = usize::from(component);
                assert_eq!(styles[index], state.coding_style(tile, component));
                assert_eq!(declarations[index], state.quantization(tile, component));
            }
        }
    }

    /// A project-authored codestream of `count` unsigned 8-bit components on
    /// 255 x 257 one-sample tiles, 65,535 tiles in all: 5-3 with no
    /// decomposition levels, one LRCP layer and no quantisation. With
    /// `packets`, each tile-part carries one empty packet per component, so
    /// every sample decodes to the level-shifted zero, 128; without them each
    /// tile-part is empty, which admission refuses only after resolving it.
    fn one_sample_tile_codestream(count: u16, packets: bool) -> Vec<u8> {
        let mut stream = vec![0xff, 0x4f, 0xff, 0x51];
        stream.extend_from_slice(&(38 + 3 * count).to_be_bytes());
        stream.extend_from_slice(&0_u16.to_be_bytes());
        for value in [255_u32, 257, 0, 0, 1, 1, 0, 0] {
            stream.extend_from_slice(&value.to_be_bytes());
        }
        stream.extend_from_slice(&count.to_be_bytes());
        for _ in 0..count {
            stream.extend_from_slice(&[7, 1, 1]);
        }
        // COD: LRCP, one layer, no component transform, no decomposition
        // levels, 64 x 64 code-blocks, style 0, 5-3. QCD: no quantisation,
        // two guard bits and exponent 9.
        stream.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
        stream.extend_from_slice(&[0xff, 0x5c, 0, 4, 0x40, 9 << 3]);
        let body = if packets { usize::from(count) } else { 0 };
        for tile in 0..255_u16 * 257 {
            stream.extend_from_slice(&[0xff, 0x90, 0, 10]);
            stream.extend_from_slice(&tile.to_be_bytes());
            stream.extend_from_slice(&(14 + body as u32).to_be_bytes());
            stream.extend_from_slice(&[0, 1, 0xff, 0x93]);
            stream.resize(stream.len() + body, 0);
        }
        stream.extend_from_slice(&[0xff, 0xd9]);
        stream
    }

    #[test]
    fn tile_component_admission_is_bounded() {
        // 255 x 257 one-sample tiles and 65 components exceed 4 Mi
        // tile-components although each component holds only 65,535
        // samples: admission refuses before resolving any tile.
        let count = 65_u16;
        let stream = one_sample_tile_codestream(count, false);
        let codestream = parse(&stream).unwrap();
        let tiles = tile_rects(&codestream).unwrap().len() as u64;
        assert!(tiles * u64::from(count) > MAX_GENERAL_PART1_TILE_COMPONENTS);
        assert!(tiles * u64::from(count - 1) <= MAX_GENERAL_PART1_TILE_COMPONENTS);
        for result in [
            admit_general_part1_codestream(&stream, &codestream),
            decode_general_part1(&stream, None, None).map(|_| ()),
        ] {
            match result {
                Err(CodestreamError::Unsupported { message, .. }) => {
                    assert!(message.contains("tile-components"), "{message}");
                }
                other => panic!("expected the tile-component bound, got {other:?}"),
            }
        }
    }

    /// The tile-component bound measurement that `docs/general-part1-decode.md`
    /// reports: 64 components of 65,535 one-sample tiles, just inside the
    /// bound, decode, and 65 are refused. Run it in a release build:
    /// `cargo test --release -p emuella-j2k-codestream --lib
    /// tile_component_bound_measurement -- --ignored --nocapture`.
    #[test]
    #[ignore = "tile-component bound measurement; run explicitly in release mode"]
    fn tile_component_bound_measurement() {
        let inside = one_sample_tile_codestream(64, true);
        let started = std::time::Instant::now();
        let decoded = decode_general_part1(&inside, None, None).unwrap();
        let decode_time = started.elapsed();
        assert_eq!((decoded.width, decoded.height), (255, 257));
        assert_eq!(decoded.components.len(), 64);
        assert!(decoded.components.iter().all(|component| {
            component.samples.len() == 255 * 257
                && component.samples.iter().all(|sample| *sample == 128)
        }));

        let outside = one_sample_tile_codestream(65, true);
        let started = std::time::Instant::now();
        let refused = decode_general_part1(&outside, None, None);
        let refusal_time = started.elapsed();
        assert!(
            matches!(refused, Err(CodestreamError::Unsupported { .. })),
            "{refused:?}"
        );

        // The peak resident set of this process, where Linux reports it.
        let peak = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("VmHWM:"))
                    .map(|value| value.trim().to_owned())
            })
            .unwrap_or_else(|| "unavailable".to_owned());
        println!(
            "tile-components={} decode={decode_time:.2?} refusal={refusal_time:.2?} \
             peak_resident_set={peak}",
            64 * 255 * 257
        );
    }

    #[test]
    fn planned_decode_refuses_an_admission_of_another_codestream() {
        let mut spec = SyntheticSpec::new(13, 9);
        spec.component_transform = true;
        let originals = components(&spec, &[(8, false); 3]);
        let bytes = encode(&spec, &originals);
        let codestream = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &codestream).unwrap();
        let decoded =
            decode_general_part1_planned(&bytes, &codestream, &admission, None, None).unwrap();
        for (decoded, original) in decoded.components.iter().zip(&originals) {
            assert_matches(&spec, decoded, original, "own admission");
        }

        // Another SIZ, and so another tile grid.
        let other_spec = SyntheticSpec::new(14, 9);
        let other = encode(&other_spec, &components(&other_spec, &[(8, false); 3]));
        // The same layout with the component transform switched off in COD,
        // so only the tile's effective coding style tells them apart.
        let cod = codestream
            .markers
            .iter()
            .find(|segment| segment.marker == Marker::Cod)
            .unwrap();
        let mut no_transform = bytes.clone();
        no_transform[cod.data_offset + 4] = 0;
        // The same SIZ, length and marker count with another code-block
        // style in COD, which the tiles' component transform does not show.
        let mut other_style = bytes.clone();
        other_style[cod.data_offset + 8] ^= 0x02;
        // The same SIZ and markers with one more byte of input.
        let mut longer = bytes.clone();
        longer.push(0);
        for (input, context) in [
            (&other, "another SIZ"),
            (&no_transform, "another component transform"),
            (&other_style, "another code-block style"),
            (&longer, "another input length"),
        ] {
            let parsed = parse(input).ok();
            let parsed = parsed.as_ref().unwrap_or(&codestream);
            let result = decode_general_part1_planned(input, parsed, &admission, None, None);
            match result {
                Err(CodestreamError::InvalidMarker { message, .. }) => {
                    assert!(
                        message.contains("another codestream"),
                        "{context}: {message}"
                    );
                }
                other => panic!("{context}: expected a foreign admission, got {other:?}"),
            }
        }
        // The admission of the switched codestream decodes it.
        let parsed = parse(&no_transform).unwrap();
        assert!(plan_general_part1_codestream(&no_transform, &parsed).is_ok());
    }

    std::thread_local! {
        /// Whether [`decode_request`] gives its decodes a storage to keep.
        static KEEP_STORAGE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    }

    /// Decode `request` on one thread, keeping its storage in `storage` if
    /// it names one, and return its work too.
    fn decode_with_storage(
        bytes: &[u8],
        request: GeneralPart1Request<'_>,
        storage: Option<&GeneralPart1Storage>,
    ) -> Result<(DecodedImage, GeneralPart1Work)> {
        let parsed = parse(bytes).unwrap();
        let admission = plan_general_part1_codestream(bytes, &parsed).unwrap();
        let control = GeneralPart1Control {
            storage,
            ..GeneralPart1Control::default().with_threads(1)
        };
        decode_admitted_controlled(
            bytes,
            &parsed,
            admission.admitted_tiles(),
            request,
            TilePayloads::Input,
            control,
            None,
        )
        .map(|decoded| decoded.expect("nothing stops this decode"))
    }

    /// Decode `bytes` as `request` asks, through one admission. A decode
    /// that succeeds must read exactly the tiles, in order, that
    /// [`general_part1_request_tiles`] names for the request.
    fn decode_request(bytes: &[u8], request: GeneralPart1Request<'_>) -> Result<DecodedImage> {
        let parsed = parse(bytes).unwrap();
        let admission = plan_general_part1_codestream(bytes, &parsed).unwrap();
        DECODED_TILE_INDICES.with(|indices| indices.borrow_mut().clear());
        let decoded = if KEEP_STORAGE.with(core::cell::Cell::get) {
            decode_with_storage(bytes, request, Some(&GeneralPart1Storage::default()))
                .map(|(image, _)| image)
        } else {
            decode_general_part1_request(bytes, &parsed, &admission, request)
        };
        if decoded.is_ok() {
            let read = DECODED_TILE_INDICES.with(|indices| indices.take());
            let named: Vec<u16> = general_part1_request_tiles(bytes, &parsed, &admission, request)
                .unwrap()
                .iter()
                .map(|tile| tile.tile_index)
                .collect();
            assert_eq!(named, read, "{request:?}");
        }
        decoded
    }

    fn reduced_request(discard_levels: u8) -> GeneralPart1Request<'static> {
        GeneralPart1Request {
            discard_levels,
            ..GeneralPart1Request::default()
        }
    }

    /// Check a reduced decode of `selection` (every component when `None`)
    /// against the forward low band of each tile-component: exactly when
    /// `tolerance` is zero, as for the lossless 5-3 path, and otherwise
    /// within `tolerance` of the unquantised 9-7 band.
    fn assert_reduced(
        spec: &SyntheticSpec,
        originals: &[SyntheticComponent],
        request: GeneralPart1Request<'_>,
        tolerance: f64,
    ) {
        let bytes = encode(spec, originals);
        let discard_levels = request.discard_levels;
        let context = alloc::format!("{request:?} of {spec:?}");
        let decoded =
            decode_request(&bytes, request).unwrap_or_else(|error| panic!("{context}: {error}"));
        let reference = reduced_reference(
            spec,
            originals,
            discard_levels,
            request.before_component_transform,
        );
        let scale = 1_u32 << discard_levels;
        let reduced =
            |origin: u32, length: u32| (origin + length).div_ceil(scale) - origin.div_ceil(scale);
        assert_eq!(
            (decoded.width, decoded.height),
            (
                reduced(spec.image_origin.0, spec.width),
                reduced(spec.image_origin.1, spec.height)
            ),
            "{context}"
        );
        let selection: Vec<u16> = match request.components {
            Some(indices) => indices.to_vec(),
            None => (0..originals.len() as u16).collect(),
        };
        assert_eq!(decoded.components.len(), selection.len(), "{context}");
        for (decoded, index) in decoded.components.iter().zip(&selection) {
            let original = &originals[usize::from(*index)];
            let half = 1_i64 << (original.bits_per_sample - 1);
            let (minimum, maximum, shift) = if original.signed {
                (-half, half - 1, 0)
            } else {
                (0, 2 * half - 1, half)
            };
            let values = unpacked(original.bits_per_sample, original.signed, &decoded.samples);
            let expected = &reference[usize::from(*index)];
            assert_eq!(values.len(), expected.len(), "component {index}: {context}");
            for (position, (value, expected)) in values.iter().zip(expected).enumerate() {
                let expected = (expected + shift as f64).clamp(minimum as f64, maximum as f64);
                let error = (*value as f64 - expected).abs();
                assert!(
                    error <= tolerance,
                    "component {index} sample {position}: {value} against {expected}: {context}"
                );
            }
        }
    }

    #[test]
    fn reduced_decode_returns_the_forward_low_band_of_every_tile_component() {
        // Odd image and tile origins with subsampled components (B-2, B-12).
        let mut subsampled = base();
        subsampled.image_origin = (3, 5);
        subsampled.tile_origin = (1, 2);
        subsampled.sampling = vec![(2, 1), (1, 3), (1, 1)];
        subsampled.progression = ProgressionOrder::Cprl;
        let formats = [(8, false), (12, true), (5, false)];
        // A tile grid whose tiles start at odd reference-grid positions.
        let mut tiled = base();
        tiled.image_origin = (3, 1);
        tiled.tile_size = Some((10, 7));
        tiled.decomposition_levels = 2;
        tiled.progression = ProgressionOrder::Rpcl;
        // One-column tiles at odd x leave tile-components with no samples
        // at full resolution and, more often, at each reduction (B-12, B-14).
        let mut columns = SyntheticSpec::new(13, 11);
        columns.image_origin = (1, 1);
        columns.tile_origin = (1, 0);
        columns.tile_size = Some((3, 4));
        columns.decomposition_levels = 2;
        columns.sampling = vec![(1, 1), (2, 1)];
        for (spec, formats) in [
            (&subsampled, &formats[..]),
            (&tiled, &formats[..1]),
            (&columns, &formats[..2]),
        ] {
            let originals = components(spec, formats);
            for discard_levels in 0..=spec.decomposition_levels {
                assert_reduced(spec, &originals, reduced_request(discard_levels), 0.0);
            }
            let reversed: Vec<u16> = (0..formats.len() as u16).rev().collect();
            let request = GeneralPart1Request {
                components: Some(&reversed),
                ..reduced_request(1)
            };
            assert_reduced(spec, &originals, request, 0.0);
        }

        let mut irreversible = subsampled.clone();
        irreversible.irreversible = true;
        let originals = components(&irreversible, &formats);
        for discard_levels in 0..=irreversible.decomposition_levels {
            assert_reduced(
                &irreversible,
                &originals,
                reduced_request(discard_levels),
                2.0,
            );
        }
    }

    #[test]
    fn reduction_is_bounded_by_the_fewest_decomposition_levels() {
        let mut spec = base();
        spec.tile_size = Some((16, 16));
        let mut coding = base();
        coding.tile_size = Some((16, 16));
        coding.decomposition_levels = 1;
        let mut entry = SyntheticTileOverride::new(2, coding);
        entry.cod = true;
        spec.tile_overrides = vec![entry];
        let originals = components(&spec, &[(8, false)]);
        let bytes = encode(&spec, &originals);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        assert_eq!(
            general_part1_decomposition_levels(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request::default()
            )
            .unwrap(),
            1
        );
        assert_reduced(&spec, &originals, reduced_request(1), 0.0);
        for discard_levels in [2, 33] {
            match decode_request(&bytes, reduced_request(discard_levels)) {
                Err(CodestreamError::Unsupported {
                    construct: UnsupportedConstruct::Transform,
                    ..
                }) => {}
                other => panic!("reduction {discard_levels}: {other:?}"),
            }
        }
    }

    #[test]
    fn codestream_components_precede_the_inverse_component_transform() {
        let formats = [(8, false), (8, false), (8, false), (10, true)];
        for irreversible in [false, true] {
            let mut spec = base();
            spec.image_origin = (2, 1);
            spec.tile_size = Some((20, 13));
            spec.component_transform = true;
            spec.irreversible = irreversible;
            let originals = components(&spec, &formats);
            let tolerance = if irreversible { 2.0 } else { 0.0 };
            let selections: [&[u16]; 3] = [&[0], &[3, 0], &[3]];
            for selection in selections {
                for discard_levels in 0..=spec.decomposition_levels {
                    let request = GeneralPart1Request {
                        components: Some(selection),
                        discard_levels,
                        before_component_transform: true,
                        ..GeneralPart1Request::default()
                    };
                    assert_reduced(&spec, &originals, request, tolerance);
                }
            }
            // After the inverse transform, a reduced component is the low
            // band of the original component; 9-7 is linear, so only
            // quantisation and rounding separate them.
            if irreversible {
                for discard_levels in 1..=spec.decomposition_levels {
                    assert_reduced(&spec, &originals, reduced_request(discard_levels), 3.0);
                }
            }
            let bytes = encode(&spec, &originals);
            let chroma: [Option<&[u16]>; 3] = [None, Some(&[1]), Some(&[0, 2])];
            for components in chroma {
                let request = GeneralPart1Request {
                    components,
                    before_component_transform: true,
                    ..GeneralPart1Request::default()
                };
                match decode_request(&bytes, request) {
                    Err(CodestreamError::Unsupported {
                        construct: UnsupportedConstruct::Transform,
                        ..
                    }) => {}
                    other => panic!("{components:?}: {other:?}"),
                }
            }
            let parsed = parse(&bytes).unwrap();
            assert!(signals_component_transform(&bytes, &parsed).unwrap());
            assert!(
                plan_general_part1_codestream(&bytes, &parsed)
                    .unwrap()
                    .component_transform()
            );
        }

        // Without a component transform both domains are the same.
        let spec = base();
        let originals = components(&spec, &formats[..3]);
        let bytes = encode(&spec, &originals);
        let parsed = parse(&bytes).unwrap();
        assert!(!signals_component_transform(&bytes, &parsed).unwrap());
        let image = decode_request(&bytes, reduced_request(1)).unwrap();
        let codestream = decode_request(
            &bytes,
            GeneralPart1Request {
                before_component_transform: true,
                ..reduced_request(1)
            },
        )
        .unwrap();
        assert_eq!(image, codestream);
    }

    /// The part of `whole`, a decode of the image area, that a decode of
    /// `region` with the same request returns.
    fn crop(
        siz: &SizMarker,
        whole: &DecodedImage,
        selection: &[u16],
        region: ReferenceGridRect,
        discard_levels: u8,
    ) -> DecodedImage {
        let image = siz.image_reference_rect().unwrap();
        let unit = ReducedWindow::new(region, 1, 1, discard_levels).unwrap();
        let (width, height) = unit.dimensions().unwrap();
        let components = selection
            .iter()
            .zip(&whole.components)
            .map(|(index, plane)| {
                let component = &siz.components[usize::from(*index)];
                let (horizontal, vertical) = (
                    component.horizontal_separation,
                    component.vertical_separation,
                );
                let bytes = sample_bytes(component);
                let full = ReducedWindow::new(image, horizontal, vertical, discard_levels).unwrap();
                let part =
                    ReducedWindow::new(region, horizontal, vertical, discard_levels).unwrap();
                let stride = (full.x1 - full.x0) as usize * bytes;
                let mut samples = Vec::new();
                for row in part.y0..part.y1 {
                    let start =
                        (row - full.y0) as usize * stride + (part.x0 - full.x0) as usize * bytes;
                    samples.extend_from_slice(
                        &plane.samples[start..start + (part.x1 - part.x0) as usize * bytes],
                    );
                }
                DecodedComponent { samples }
            })
            .collect();
        DecodedImage {
            width: width as u32,
            height: height as u32,
            components,
            ..whole.clone()
        }
    }

    /// Regions of the image area of `siz`: every corner sample, a single
    /// row and column, the whole area and a deterministic spread of others,
    /// many crossing tile boundaries.
    fn regions(siz: &SizMarker) -> Vec<ReferenceGridRect> {
        let image = siz.image_reference_rect().unwrap();
        let (x0, y0, x1, y1) = (image.x0(), image.y0(), image.x1(), image.y1());
        let mut regions = vec![
            image,
            ReferenceGridRect::new(x0, y0, x0 + 1, y0 + 1).unwrap(),
            ReferenceGridRect::new(x1 - 1, y1 - 1, x1, y1).unwrap(),
            ReferenceGridRect::new(x0, y1 - 1, x0 + 1, y1).unwrap(),
            ReferenceGridRect::new(x1 - 1, y0, x1, y0 + 1).unwrap(),
            ReferenceGridRect::new(x0, (y0 + y1) / 2, x1, (y0 + y1) / 2 + 1).unwrap(),
            ReferenceGridRect::new((x0 + x1) / 2, y0, (x0 + x1) / 2 + 1, y1).unwrap(),
        ];
        let mut state = 0x2545_f491_u32;
        let mut next = |bound: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % bound
        };
        for _ in 0..24 {
            let (left, top) = (x0 + next(x1 - x0), y0 + next(y1 - y0));
            let right = left + 1 + next(x1 - left);
            let bottom = top + 1 + next(y1 - top);
            regions.push(ReferenceGridRect::new(left, top, right, bottom).unwrap());
        }
        regions
    }

    /// Check that every region of `spec` decodes, at every reduction, as the
    /// matching crop of the image-area decode of the same `request`, or is
    /// refused when its projection holds no sample of a selected component.
    fn assert_regions_match_crops(
        spec: &SyntheticSpec,
        originals: &[SyntheticComponent],
        request: GeneralPart1Request<'_>,
    ) {
        let bytes = encode(spec, originals);
        for discard_levels in 0..=spec.decomposition_levels {
            assert_reduced_regions_match_crops(
                &bytes,
                GeneralPart1Request {
                    discard_levels,
                    ..request
                },
                spec,
            );
        }
    }

    /// Check that every region of `bytes` decodes, at the reduction of
    /// `request`, as the matching crop of the image-area decode of the same
    /// `request`, or is refused when its projection holds no sample of a
    /// selected component. `spec` names the codestream in failures.
    fn assert_reduced_regions_match_crops(
        bytes: &[u8],
        request: GeneralPart1Request<'_>,
        spec: &SyntheticSpec,
    ) {
        let siz = parse(bytes).unwrap().siz;
        let selection: Vec<u16> = match request.components {
            Some(indices) => indices.to_vec(),
            None => (0..siz.component_count()).collect(),
        };
        let discard_levels = request.discard_levels;
        let whole = decode_request(bytes, request).unwrap();
        for region in regions(&siz) {
            let context = alloc::format!("{region:?} of {request:?} of {spec:?}");
            let part = decode_request(
                bytes,
                GeneralPart1Request {
                    region: Some(region),
                    ..request
                },
            );
            let empty = core::iter::once((1, 1))
                .chain(selection.iter().map(|index| {
                    let component = &siz.components[usize::from(*index)];
                    (
                        component.horizontal_separation,
                        component.vertical_separation,
                    )
                }))
                .any(|(horizontal, vertical)| {
                    ReducedWindow::new(region, horizontal, vertical, discard_levels)
                        .unwrap()
                        .is_empty()
                });
            if empty {
                assert!(
                    matches!(part, Err(CodestreamError::InvalidMarker { .. })),
                    "{context}: {part:?}"
                );
                continue;
            }
            let part = part.unwrap_or_else(|error| panic!("{context}: {error}"));
            assert_eq!(
                part,
                crop(&siz, &whole, &selection, region, discard_levels),
                "{context}"
            );
        }
    }

    #[test]
    fn regions_equal_crops_of_the_whole_decode_across_tile_grids_and_origins() {
        let formats = [(8, false), (12, true), (5, false)];
        for irreversible in [false, true] {
            // A tile grid at odd image and tile origins, with small
            // code-blocks so that regions select some of them.
            let mut tiled = base();
            tiled.image_origin = (3, 5);
            tiled.tile_origin = (1, 2);
            tiled.tile_size = Some((14, 11));
            tiled.code_block_exponents = (2, 2);
            tiled.progression = ProgressionOrder::Rpcl;
            tiled.irreversible = irreversible;
            let originals = components(&tiled, &formats);
            assert_regions_match_crops(&tiled, &originals, GeneralPart1Request::default());

            // Subsampled components, including separation three, in one
            // tile with explicit precincts.
            let mut subsampled = base();
            subsampled.image_origin = (5, 2);
            subsampled.sampling = vec![(2, 1), (1, 3), (3, 2)];
            subsampled.code_block_exponents = (2, 3);
            subsampled.progression = ProgressionOrder::Cprl;
            subsampled.irreversible = irreversible;
            explicit_precincts(&mut subsampled);
            let originals = components(&subsampled, &formats);
            let reversed = [2, 0, 1, 0];
            assert_regions_match_crops(
                &subsampled,
                &originals,
                GeneralPart1Request {
                    components: Some(&reversed),
                    ..GeneralPart1Request::default()
                },
            );

            // One-column tiles at odd positions leave tile-components with
            // no samples, and subsampling empties more of them.
            let mut columns = SyntheticSpec::new(13, 11);
            columns.image_origin = (1, 1);
            columns.tile_origin = (1, 0);
            columns.tile_size = Some((3, 4));
            columns.decomposition_levels = 2;
            columns.code_block_exponents = (2, 2);
            columns.sampling = vec![(1, 1), (2, 1)];
            columns.irreversible = irreversible;
            let originals = components(&columns, &formats[..2]);
            assert_regions_match_crops(&columns, &originals, GeneralPart1Request::default());
        }
    }

    #[test]
    fn regions_equal_crops_with_component_transforms_layers_and_domains() {
        let formats = [(8, false), (8, false), (8, false), (10, true)];
        for irreversible in [false, true] {
            let mut spec = base();
            spec.image_origin = (2, 1);
            spec.tile_size = Some((20, 13));
            spec.component_transform = true;
            spec.irreversible = irreversible;
            let originals = components(&spec, &formats);
            let chroma = [2, 3];
            let luma = [3, 0];
            for request in [
                GeneralPart1Request::default(),
                GeneralPart1Request {
                    components: Some(&chroma),
                    max_layers: Some(2),
                    ..GeneralPart1Request::default()
                },
                GeneralPart1Request {
                    components: Some(&luma),
                    before_component_transform: true,
                    max_layers: Some(1),
                    ..GeneralPart1Request::default()
                },
            ] {
                assert_regions_match_crops(&spec, &originals, request);
            }
        }
        // Reversible components above 16 bits keep every code-block.
        let mut wide = base();
        wide.tile_size = Some((16, 16));
        wide.code_block_exponents = (2, 2);
        let originals = components(&wide, &[(24, true), (20, false)]);
        assert_regions_match_crops(&wide, &originals, GeneralPart1Request::default());
    }

    /// The tile-components that `run` synthesises only over their output
    /// window.
    fn windowed_syntheses(run: impl FnOnce()) -> usize {
        WINDOWED_SYNTHESES.with(|count| count.set(0));
        run();
        WINDOWED_SYNTHESES.with(core::cell::Cell::get)
    }

    /// Check that every region of `spec` decodes as the matching crop of
    /// the image-area decode at every reduction, and that some tile-component
    /// synthesises windowed at each reduction that retains a decomposed
    /// resolution, and none at the reduction to resolution zero, which has
    /// no synthesis.
    fn assert_windowed_at_every_reduction(
        spec: &SyntheticSpec,
        originals: &[SyntheticComponent],
        request: GeneralPart1Request<'_>,
    ) {
        let bytes = encode(spec, originals);
        for discard_levels in 0..=spec.decomposition_levels {
            let request = GeneralPart1Request {
                discard_levels,
                ..request
            };
            let windowed = windowed_syntheses(|| {
                assert_reduced_regions_match_crops(&bytes, request, spec);
            });
            assert_eq!(
                windowed > 0,
                discard_levels < spec.decomposition_levels,
                "{windowed} windowed at {request:?} of {spec:?}"
            );
        }
    }

    /// Regions decoded through windowed synthesis equal crops of the
    /// image-area decode, which synthesises every tile-component whole, at
    /// every reduction: across tile edges, image and tile origins whose
    /// tile-components start at a multiple of two to the power of their
    /// levels and others that do not, odd sizes, subsampled components, both
    /// wavelet transforms, both component domains and classic and HT
    /// code-blocks. Each reduction that retains a decomposed resolution
    /// synthesises some tile-component windowed.
    #[test]
    fn windowed_regions_equal_crops_across_positions_reductions_and_domains() {
        let formats = [(8, false), (12, true), (5, false)];
        for irreversible in [false, true] {
            for style in [0, HT] {
                // One tile of odd size at the reference-grid origin.
                let mut single = base();
                single.code_block_exponents = (2, 2);
                // A tile grid whose tile-components start at multiples of 8,
                // so every tile synthesises windowed at every reduction.
                let mut grid = SyntheticSpec::new(53, 45);
                grid.image_origin = (8, 16);
                grid.tile_origin = (8, 16);
                grid.tile_size = Some((24, 16));
                grid.decomposition_levels = 3;
                grid.code_block_exponents = (2, 2);
                grid.progression = ProgressionOrder::Rpcl;
                // An odd image origin: the first tile synthesises whole and
                // the others windowed.
                let mut offset = SyntheticSpec::new(45, 39);
                offset.image_origin = (3, 5);
                offset.tile_size = Some((16, 16));
                offset.decomposition_levels = 2;
                offset.code_block_exponents = (2, 2);
                // Subsampled components, including separation three, on
                // tiles whose origins every separation divides.
                let mut subsampled = SyntheticSpec::new(101, 70);
                subsampled.tile_size = Some((48, 48));
                subsampled.sampling = vec![(2, 1), (1, 3), (3, 2)];
                subsampled.decomposition_levels = 3;
                subsampled.code_block_exponents = (2, 3);
                subsampled.progression = ProgressionOrder::Cprl;
                let reversed = [2, 0, 1];
                for (spec, request) in [
                    (single, GeneralPart1Request::default()),
                    (grid, GeneralPart1Request::default()),
                    (offset, GeneralPart1Request::default()),
                    (
                        subsampled,
                        GeneralPart1Request {
                            components: Some(&reversed),
                            ..GeneralPart1Request::default()
                        },
                    ),
                ] {
                    let mut spec = with_style(&spec, style);
                    spec.irreversible = irreversible;
                    let originals = components(&spec, &formats);
                    assert_windowed_at_every_reduction(&spec, &originals, request);
                }

                // Both component domains under a component transform.
                let mut spec = base();
                spec.image_origin = (8, 0);
                spec.tile_size = Some((24, 16));
                spec.component_transform = true;
                let mut spec = with_style(&spec, style);
                spec.irreversible = irreversible;
                let originals =
                    components(&spec, &[(8, false), (8, false), (8, false), (10, true)]);
                let luma = [3, 0];
                let chroma = [2, 1];
                for request in [
                    GeneralPart1Request::default(),
                    GeneralPart1Request {
                        components: Some(&chroma),
                        ..GeneralPart1Request::default()
                    },
                    GeneralPart1Request {
                        components: Some(&luma),
                        before_component_transform: true,
                        ..GeneralPart1Request::default()
                    },
                ] {
                    assert_windowed_at_every_reduction(&spec, &originals, request);
                }
            }
        }
    }

    /// A small region of a large tile decodes only the code-blocks that its
    /// windowed synthesis needs, far fewer than the image-area decode, and
    /// still returns the crop of that decode. Every window plan checks, in
    /// tests, that the code-block selection keeps only band intervals
    /// inside the plan's required sub-band regions.
    #[test]
    fn a_small_window_of_a_large_tile_decodes_only_its_synthesis_support() {
        let mut spec = SyntheticSpec::new(256, 256);
        spec.decomposition_levels = 5;
        spec.code_block_exponents = (3, 3);
        let counts = |bytes: &[u8], region: Option<ReferenceGridRect>| {
            DECODED_CODE_BLOCKS.with(|blocks| blocks.set(0));
            SUPPORT_CHECKS.with(|checks| checks.set(0));
            let mut decoded = None;
            let windowed = windowed_syntheses(|| {
                decoded = Some(
                    decode_request(
                        bytes,
                        GeneralPart1Request {
                            region,
                            ..GeneralPart1Request::default()
                        },
                    )
                    .unwrap(),
                );
            });
            (
                decoded.unwrap(),
                DECODED_CODE_BLOCKS.with(core::cell::Cell::get),
                windowed,
                SUPPORT_CHECKS.with(core::cell::Cell::get),
            )
        };
        for irreversible in [false, true] {
            for style in [0, HT] {
                let mut spec = with_style(&spec, style);
                spec.irreversible = irreversible;
                let originals = components(&spec, &[(8, false)]);
                let bytes = encode(&spec, &originals);
                let siz = parse(&bytes).unwrap().siz;
                let (whole, all, whole_windowed, _) = counts(&bytes, None);
                // Every code-block of every band: 16 by 16 in each of the
                // three bands of the highest resolution, a quarter as many
                // at each lower one, and one in the lowest LL band.
                assert_eq!(all, 3 * (256 + 64 + 16 + 4 + 1) + 1, "{spec:?}");
                assert_eq!(whole_windowed, 0, "{spec:?}");
                for region in [
                    ReferenceGridRect::new(120, 124, 128, 132).unwrap(),
                    ReferenceGridRect::new(0, 0, 3, 5).unwrap(),
                    ReferenceGridRect::new(201, 37, 219, 40).unwrap(),
                ] {
                    let (part, blocks, windowed, checks) = counts(&bytes, Some(region));
                    let context = alloc::format!("{region:?} of {spec:?}");
                    assert_eq!((windowed, checks), (1, 1), "{context}");
                    assert!(blocks * 16 < all, "{blocks} of {all}: {context}");
                    assert_eq!(part, crop(&siz, &whole, &[0], region, 0), "{context}");
                }
            }
        }
    }

    /// Run `run` and return how many slots held bands instead of whole
    /// planes.
    fn held_bands(run: impl FnOnce()) -> usize {
        BAND_PLANES.with(|count| count.set(0));
        run();
        BAND_PLANES.with(core::cell::Cell::get)
    }

    /// [`held_bands`] with every plane as large as those that hold bands
    /// whatever the decode keeps.
    fn band_planes(run: impl FnOnce()) -> usize {
        LARGE_PLANE.with(|samples| samples.set(0));
        let held = held_bands(run);
        LARGE_PLANE.with(|samples| samples.set(LARGE_PLANE_SAMPLES));
        held
    }

    /// The region tests of this module hold however their tiles hold the
    /// coefficients that their windows need: as bands, as decodes that keep
    /// no storage and tiles with planes above 4 Mi samples do, and as the
    /// smaller whole planes of decodes that keep their storage. They cover
    /// tile grids, origins, subsampling, reductions to the lowest
    /// resolution, both transforms with and without their component
    /// transform, and samples whose windowed synthesis falls back to the
    /// whole plane.
    #[test]
    fn regions_decoded_into_bands_or_planes_equal_crops_of_the_whole_decode() {
        for test in [
            regions_equal_crops_of_the_whole_decode_across_tile_grids_and_origins,
            regions_equal_crops_with_component_transforms_layers_and_domains,
            windowed_regions_equal_crops_across_positions_reductions_and_domains,
            windowed_synthesis_stays_whole_where_it_has_no_exact_form,
            culled_regions_of_extreme_16_bit_reversible_components_equal_crops,
        ] {
            assert!(held_bands(test) > 0);
            assert!(band_planes(test) > 0);
            KEEP_STORAGE.with(|keep| keep.set(true));
            let kept = held_bands(test);
            KEEP_STORAGE.with(|keep| keep.set(false));
            assert_eq!(kept, 0);
        }
        // Whole tiles never hold bands.
        let spec = base();
        let originals = components(&spec, &[(8, false)]);
        let bytes = encode(&spec, &originals);
        let held = band_planes(|| {
            decode_request(&bytes, GeneralPart1Request::default()).unwrap();
        });
        assert_eq!(held, 0);
    }

    /// A window too large for the storage allowance of one large plane is
    /// still held as bands when the components' bands, with the one window
    /// storage they share, are smaller than their whole planes: three
    /// components here, and not one.
    #[test]
    fn components_hold_bands_where_their_windows_are_smaller_together() {
        let mut spec = SyntheticSpec::new(1024, 1024);
        spec.decomposition_levels = 3;
        spec.code_block_exponents = (6, 6);
        let region = ReferenceGridRect::new(301, 270, 781, 750).unwrap();
        for irreversible in [false, true] {
            spec.irreversible = irreversible;
            for (formats, expected) in [
                (vec![(8, false)], 0),
                (vec![(8, false), (8, false), (8, false)], 3),
            ] {
                let selected: Vec<u16> = (0..formats.len() as u16).collect();
                let bytes = encode(&spec, &components(&spec, &formats));
                let siz = parse(&bytes).unwrap().siz;
                let whole = decode_request(&bytes, GeneralPart1Request::default()).unwrap();
                let request = GeneralPart1Request {
                    region: Some(region),
                    ..GeneralPart1Request::default()
                };
                let mut part = None;
                let mut windowed = 0;
                let held = band_planes(|| {
                    windowed = windowed_syntheses(|| {
                        part = Some(decode_request(&bytes, request).unwrap());
                    });
                });
                let context = alloc::format!("{formats:?}, irreversible {irreversible}");
                assert_eq!((held, windowed), (expected, expected), "{context}");
                assert!(
                    part.unwrap() == crop(&siz, &whole, &selected, region, 0),
                    "{context}"
                );
            }
        }
    }

    /// A decode that keeps no storage holds bands in place of planes of any
    /// size (emuella-j2k#256), and one that keeps its storage holds the
    /// planes. Both synthesise the same slots windowed, and return the same
    /// samples and work: the three components whose windows are smaller only
    /// together stay whole in both.
    #[test]
    fn decodes_that_keep_no_storage_hold_the_bands_of_small_planes() {
        let mut spec = SyntheticSpec::new(1024, 1024);
        spec.decomposition_levels = 3;
        spec.code_block_exponents = (6, 6);
        let small = ReferenceGridRect::new(192, 192, 832, 832).unwrap();
        let large = ReferenceGridRect::new(301, 270, 781, 750).unwrap();
        for irreversible in [false, true] {
            spec.irreversible = irreversible;
            for (count, region, discard_levels, expected) in [
                (1, small, 1, 1),
                (3, small, 1, 3),
                (1, small, 3, 1),
                (1, large, 0, 0),
                (3, large, 0, 0),
            ] {
                let bytes = encode(&spec, &components(&spec, &vec![(8, false); count]));
                let request = GeneralPart1Request {
                    region: Some(region),
                    discard_levels,
                    ..GeneralPart1Request::default()
                };
                let decode = |storage: Option<&GeneralPart1Storage>| {
                    let mut decoded = None;
                    let held = held_bands(|| {
                        decoded = Some(decode_with_storage(&bytes, request, storage).unwrap());
                    });
                    (decoded.unwrap(), held)
                };
                let (once, held) = decode(None);
                let (kept, kept_held) = decode(Some(&GeneralPart1Storage::default()));
                let context = alloc::format!("{count} {region:?} {discard_levels}, {irreversible}");
                assert_eq!((held, kept_held), (expected, 0), "{context}");
                assert!(once == kept, "{context}");
            }
        }
    }

    /// A windowed decode refuses an overflow of whole synthesis by any
    /// coefficient of the code-blocks it decodes, those outside its window's
    /// bands included, whatever the size of its plane (emuella-j2k#271) and
    /// whether or not it keeps its storage. The bit-planes that images of up
    /// to 16 bits declare prove that none can, so their windows hold bands.
    #[test]
    fn windows_hold_bands_only_where_no_coefficient_can_overflow() {
        let request = GeneralPart1Request {
            region: Some(ReferenceGridRect::new(4, 4, 8, 8).unwrap()),
            ..GeneralPart1Request::default()
        };
        // Planes up to the size that decodes keeping their storage hold
        // whole, and larger ones.
        for large in [false, true] {
            let count = |run: &mut dyn FnMut()| {
                if large {
                    band_planes(run)
                } else {
                    held_bands(run)
                }
            };
            for ht in [false, true] {
                let mut spec = SyntheticSpec::new(64, 64);
                spec.code_block_exponents = (6, 6);
                spec.code_block_style = if ht { 0x40 } else { 0 };
                for levels in 1..=3 {
                    spec.decomposition_levels = levels;
                    spec.oversized_band_corners = Some((1 << 30) - 1);
                    let bytes = encode(&spec, &components(&spec, &[(8, false)]));
                    for storage in [None, Some(&GeneralPart1Storage::default())] {
                        let held = count(&mut || {
                            let error = decode_with_storage(&bytes, request, storage).unwrap_err();
                            assert!(
                                alloc::format!("{error}").contains("5-3 synthesis overflowed"),
                                "{large} {levels} {ht}: {error:?}"
                            );
                        });
                        assert_eq!(held, 0, "{large} {levels} {ht}");
                    }
                }
                spec.oversized_band_corners = None;
                for irreversible in [false, true] {
                    spec.irreversible = irreversible;
                    for (levels, bits) in [(1, 8), (5, 8), (5, 16)] {
                        spec.decomposition_levels = levels;
                        let bytes = encode(&spec, &components(&spec, &[(bits, false)]));
                        for (storage, expected) in [
                            (None, 1),
                            (Some(&GeneralPart1Storage::default()), usize::from(large)),
                        ] {
                            let held = count(&mut || {
                                decode_with_storage(&bytes, request, storage).unwrap();
                            });
                            let context =
                                alloc::format!("{large} {levels} {bits} {ht} {irreversible}");
                            assert_eq!(held, expected, "{context}");
                        }
                    }
                }
            }
        }
    }

    /// A Maxshift value adds its shift to the bit-planes of every code-block,
    /// more than prove whole synthesis safe, but realignment leaves no
    /// magnitude that needs them. The windows of such images hold bands.
    #[test]
    fn windows_of_maxshift_images_hold_bands() {
        let region = ReferenceGridRect::new(20, 24, 40, 36).unwrap();
        let mut spec = SyntheticSpec::new(128, 128);
        spec.decomposition_levels = 5;
        spec.rois = vec![roi(None, 0, 14)];
        let bytes = encode(&spec, &components(&spec, &[(12, false)]));
        let siz = parse(&bytes).unwrap().siz;
        let whole = decode_request(&bytes, GeneralPart1Request::default()).unwrap();
        let request = GeneralPart1Request {
            region: Some(region),
            ..GeneralPart1Request::default()
        };
        for large in [false, true] {
            let mut part = None;
            let run = || part = Some(decode_request(&bytes, request).unwrap());
            let held = if large {
                band_planes(run)
            } else {
                held_bands(run)
            };
            assert_eq!(held, 1, "{large}");
            assert_eq!(part.unwrap(), crop(&siz, &whole, &[0], region, 0));
        }
    }

    /// The bound that the headers give a realigned magnitude holds at both
    /// sides of the shift: the largest background coefficient keeps its
    /// value, and the largest coefficient of the region of interest is
    /// divided.
    #[test]
    fn declared_magnitudes_bound_every_realigned_coefficient() {
        for coded in 1..=30_u8 {
            assert_eq!(declared_magnitude(coded, None), 1 << coded);
            for shift in 0..=coded {
                let bound = declared_magnitude(coded, Some(shift));
                for magnitude in [(1_u32 << coded) - 1, (1 << shift) - 1, 1 << shift] {
                    let magnitude = magnitude.min((1 << coded) - 1);
                    let mut coefficients = [magnitude as i32, -(magnitude as i32)];
                    realign_bounded_maxshift_coefficients(&mut coefficients, shift).unwrap();
                    for coefficient in coefficients {
                        assert!(coefficient.unsigned_abs() < bound, "{coded} {shift}");
                    }
                }
            }
        }
    }

    /// A classic code-block of `available` bit-planes, or an HT one of `sets`.
    fn code_block(
        available: u8,
        missing: u8,
        coding_passes: u16,
        sets: Option<Vec<HtCodeBlockCodingSet>>,
    ) -> PacketCodeBlockContribution {
        PacketCodeBlockContribution {
            component_index: 0,
            resolution: 0,
            subband: PacketSubbandKind::LowLow,
            subband_index: 0,
            code_block_x: 0,
            code_block_y: 0,
            x: 0,
            y: 0,
            width: 4,
            height: 4,
            available_bitplanes: available,
            irreversible_quantization_step: None,
            missing_most_significant_bitplanes: missing,
            coding_passes,
            codeword_len: 0,
            payload_offset: 0,
            segment_ranges: Vec::new(),
            coding_segments: Vec::new(),
            ht_coded: sets.is_some(),
            expanded_ht_coding_sets: sets.map(Vec::into_boxed_slice),
        }
    }

    /// Of `n` coded bit-planes the first has one pass and the others three. An
    /// HT code-block is complete when the set that is decoded has its Cleanup
    /// pass in the last bit-plane, whatever sets follow it.
    #[test]
    fn a_code_block_is_complete_after_the_cleanup_pass_of_its_last_bit_plane() {
        for (available, missing, coding_passes, complete) in [
            (5, 4, 0, false),
            (5, 4, 1, true),
            (5, 2, 6, false),
            (5, 2, 7, true),
            (30, 0, 87, false),
            (30, 0, 88, true),
            (5, 5, 0, false),
            (5, 5, 1, false),
        ] {
            let block = code_block(available, missing, coding_passes, None);
            assert_eq!(last_bitplane_is_complete(&block), complete, "{block:?}");
        }
        let set = |cleanup_byte_len, coding_passes, missing| HtCodeBlockCodingSet {
            byte_offset: 0,
            byte_len: cleanup_byte_len,
            cleanup_byte_len,
            coding_passes,
            missing_most_significant_bitplanes: missing,
        };
        for (sets, complete) in [
            (vec![], false),
            (vec![set(9, 1, 4)], true),
            (vec![set(9, 3, 3)], false),
            (vec![set(9, 3, 3), set(9, 1, 4)], true),
            (vec![set(9, 3, 3), set(0, 0, 4)], false),
            (vec![set(9, 3, 4), set(9, 1, 5)], true),
            (vec![set(9, 3, 3), set(9, 1, 5)], false),
            (vec![set(9, 1, 5)], false),
        ] {
            let block = code_block(5, 4, 1, Some(sets));
            assert_eq!(last_bitplane_is_complete(&block), complete, "{block:?}");
        }
    }

    /// The bound that the headers give covers the largest magnitude that each
    /// quantiser reconstructs.
    #[test]
    fn declared_steps_bound_what_every_quantiser_reconstructs() {
        for bitplanes in [1, 7, 30] {
            let largest = (1_i32 << (bitplanes - 1)) - 1 + (1 << (bitplanes - 1));
            // In half steps, with the reconstruction offset.
            let coefficient = largest.checked_mul(2).unwrap() + 1;
            let bound = |quantiser| {
                f64::from(declared_steps(
                    &code_block(bitplanes, 0, 1, None),
                    None,
                    quantiser,
                ))
            };
            for deadzone in [i16::MIN, -1, 0, 1, i16::MAX] {
                let sample = <f64 as IrreversibleSample>::adjusted(-coefficient, deadzone, 0.5);
                let bound = bound(Quantiser::Scalar(deadzone));
                assert!(-sample <= bound, "{bitplanes} {deadzone}");
                assert_eq!(bound > f64::from(largest) + 1.0, deadzone < 0);
            }
            let mut coefficients = [coefficient; 16];
            trellis::reconstruct(&mut coefficients, 4, 4);
            let value = coefficients.into_iter().max().unwrap();
            assert!(f64::from(value) / 2.0 <= bound(Quantiser::Trellis));
        }
    }

    /// The headers of a grid of `grid` by `grid` tiles, each of `tile` by
    /// `tile` samples in every component of `formats`, without the packets
    /// they need.
    fn large_headers(tile: u32, grid: u32, formats: &[(u8, bool)]) -> Vec<u8> {
        let mut spec = SyntheticSpec::new(4 * grid, 4 * grid);
        spec.tile_size = Some((4, 4));
        spec.decomposition_levels = 1;
        let mut bytes = encode(&spec, &components(&spec, formats));
        let siz = first_marker(&bytes, 0xff51);
        for (at, size) in [(6, tile * grid), (10, tile * grid), (22, tile), (26, tile)] {
            bytes[siz + at..siz + at + 4].copy_from_slice(&size.to_be_bytes());
        }
        bytes
    }

    /// A request is bounded to 256 Mi samples by its window at its
    /// resolution, whatever the size of the image and of its tiles, and is
    /// refused before any packet is read.
    #[test]
    fn requests_on_large_images_are_bounded_by_their_window() {
        let window =
            |width: u32, height: u32| ReferenceGridRect::new(5, 7, 5 + width, 7 + height).unwrap();
        for (grid, tile) in [(1, 65_536), (8, 8192)] {
            for (formats, half) in [
                (&[(8, false)][..], 16_384),
                (&[(16, true), (16, true)][..], 8192),
                // A component above 16 bits counts twice.
                (&[(17, false)][..], 8192),
            ] {
                let bytes = large_headers(tile, grid, formats);
                let parsed = parse(&bytes).unwrap();
                let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
                let check = |region, discard_levels| {
                    check_general_part1_request(
                        &parsed,
                        &admission,
                        GeneralPart1Request {
                            region,
                            discard_levels,
                            ..GeneralPart1Request::default()
                        },
                    )
                };
                let refused = |result| {
                    matches!(
                        result,
                        Err(CodestreamError::Unsupported { message, .. })
                            if message.contains("256 Mi")
                    )
                };
                assert!(check(Some(window(16_384, half)), 0).is_ok());
                assert!(refused(check(Some(window(16_384, half + 1)), 0)));
                // Reduced by one level.
                assert!(check(Some(window(32_768, 2 * half)), 1).is_ok());
                assert!(refused(check(Some(window(32_768, 2 * half + 2)), 1)));
                assert!(refused(check(None, 0)));
                assert!(refused(check(None, 1)));
            }
        }
    }

    /// The storage of a window of a tile above 256 Mi samples follows the
    /// window, whatever the shape of the code-blocks it lies in: for a thin
    /// window, a small multiple of its samples.
    #[test]
    fn thin_windows_of_large_tiles_hold_storage_in_proportion() {
        let held = |bytes: &[u8], region: (u32, u32, u32, u32)| {
            WINDOW_SAMPLES.with(|samples| samples.set(0));
            let (x, y, width, height) = region;
            let decoded = decode_request(
                bytes,
                GeneralPart1Request {
                    region: Some(ReferenceGridRect::new(x, y, x + width, y + height).unwrap()),
                    ..GeneralPart1Request::default()
                },
            );
            (decoded, WINDOW_SAMPLES.with(core::cell::Cell::get))
        };
        for components in [1, 3] {
            // Code-blocks of 4 by 1024 and 1024 by 4 samples lie across the
            // window, and would hold up to a thousand times its samples.
            for (image, block, region) in [
                ((262_144, 2048), (2, 10), (0, 777, 262_144, 1)),
                ((262_144, 2048), (2, 10), (5, 0, 1, 2048)),
                ((2048, 262_144), (10, 2), (777, 0, 1, 262_144)),
                ((2048, 262_144), (10, 2), (0, 5, 2048, 1)),
            ] {
                let bytes = empty_packet_tile(image.0, image.1, components, block);
                let (decoded, samples) = held(&bytes, region);
                decoded.unwrap();
                let window = u64::from(region.2) * u64::from(region.3) * u64::from(components);
                assert!(samples > 0);
                assert!(samples <= 64 * window, "{samples} for {region:?}");
            }
        }
        // Components hold that storage one at a time, however many there are.
        let [twenty, forty] = [20, 40].map(|components| {
            let bytes = empty_packet_tile(262_144, 64, components, (10, 2));
            let (decoded, samples) = held(&bytes, (0, 37, 262_144, 1));
            decoded.unwrap();
            samples
        });
        assert!(twenty > 0);
        assert_eq!(twenty, forty);
    }

    /// A reversible window of any shape within the output bound, wide or
    /// tall, fits [`MAX_GENERAL_PART1_WINDOW_SAMPLES`] on an image up to 2^27
    /// samples long: the packet parser refuses code-blocks in more than
    /// 65,535 columns or rows of a sub-band, so no longer image decodes.
    #[test]
    fn window_storage_admits_every_reversible_window() {
        let held = |region: transform::AxisAlignedRegion, levels, transform| {
            let plan = transform::plan_window_synthesis(
                (region.x + region.width).max(1 << 20),
                (region.y + region.height).max(1 << 20),
                levels,
                region,
                transform,
            )
            .unwrap();
            window_band_samples(&plan) + window_storage(&plan)
        };
        // The most storage of a wide window, and of a tall one.
        let mut largest = [0; 2];
        for levels in [1, 2, 5, 8, 12, 20] {
            for log in 5..=27 {
                let length = 1_u32 << log;
                let most = ((1_u32 << 28) / length).min(1 << 19);
                for breadth in [1, 2, 3, 8, 32, most] {
                    if breadth > most {
                        continue;
                    }
                    for offset in [0, 1, 8, 4095, 4096, 49_155, 65_537] {
                        let wide = transform::AxisAlignedRegion {
                            x: 0,
                            y: offset,
                            width: length,
                            height: breadth,
                        };
                        let tall = transform::AxisAlignedRegion {
                            x: offset,
                            y: 0,
                            width: breadth,
                            height: length,
                        };
                        for (region, largest) in [wide, tall].into_iter().zip(&mut largest) {
                            let samples =
                                held(region, levels, transform::WaveletTransform::Reversible53);
                            assert!(
                                samples <= MAX_GENERAL_PART1_WINDOW_SAMPLES,
                                "{samples} for {region:?} at {levels}"
                            );
                            *largest = (*largest).max(samples);
                        }
                    }
                }
            }
        }
        // The bound is no looser than the longest wide window needs, and a
        // tall window needs less.
        assert!(largest[0] > MAX_GENERAL_PART1_WINDOW_SAMPLES * 9 / 10);
        assert!(largest[1] < largest[0]);
        // The longest irreversible windows, which need more, are refused.
        let longest = transform::AxisAlignedRegion {
            x: 0,
            y: 4096,
            width: 1 << 27,
            height: 2,
        };
        let irreversible = transform::WaveletTransform::Irreversible97;
        assert!(held(longest, 5, irreversible) > MAX_GENERAL_PART1_WINDOW_SAMPLES);
    }

    /// The tiles decoded at once hold at most 256 Mi samples of whole
    /// planes, and one larger tile is decoded alone.
    #[test]
    fn large_tiles_lower_the_tile_workers() {
        for (tile, formats, expected) in [
            (4096, &[(8, false)][..], 4),
            (8192, &[(8, false)][..], 4),
            (8192, &[(8, false), (8, false)][..], 2),
            (8192, &[(17, false)][..], 2),
            (8192, &[(17, false), (8, false)][..], 1),
            (16_384, &[(8, false)][..], 1),
            (32_768, &[(8, false)][..], 1),
        ] {
            let bytes = large_headers(tile, 2, formats);
            let selected = (0..formats.len() as u16).collect::<Vec<_>>();
            let (limit, _) = held_at_once(&bytes, &selected, GeneralPart1Request::default());
            assert_eq!(limit, expected, "{tile} {formats:?}");
        }
    }

    /// The most of a codestream's tiles whose planes decode at once for
    /// `request`, and the packet state that each tile holds.
    fn held_at_once(
        bytes: &[u8],
        selected: &[u16],
        request: GeneralPart1Request<'_>,
    ) -> (usize, Vec<u64>) {
        let source = crate::GeneralPart1Source::open(
            crate::source::SliceSource::new(bytes),
            crate::Part1SourceIndexLimits::default(),
        )
        .unwrap();
        let (bytes, parsed) = (source.header_bytes(), source.codestream());
        let decode = TileDecode {
            input: bytes,
            codestream: parsed,
            payloads: TilePayloads::Input,
            transforms: None,
            points: None,
            offsets: None,
            quantisers: None,
            masks: None,
            selections: &Selections::default(),
            stop: &Stop::new(None),
            selected,
            request,
            region: parsed.siz.image_reference_rect().unwrap(),
            reuse: TileReuse::default(),
        };
        let scope = CodestreamPacketScope::new(bytes, parsed, None);
        let tiles = &source.admission().tiles;
        let state = |tile: &GeneralPart1Tile| decode.packet_state(&scope, tile.rect);
        (
            decode.worker_limit(tiles).unwrap(),
            tiles.iter().map(state).collect(),
        )
    }

    /// The packet state of a tile covers every component of it, whatever the
    /// request selects and however small its planes are.
    #[test]
    fn packet_state_covers_every_component_of_a_tile() {
        let bound = crate::packet_state::MAX_PACKET_STATE_BYTES;
        let request = GeneralPart1Request {
            discard_levels: 1,
            ..GeneralPart1Request::default()
        };
        // How many tiles hold no more than the bound together.
        for (blocks, components, expected) in [(6, 1, 4), (6, 12, 4), (2, 1, 4), (2, 12, 1)] {
            let mut bytes = large_headers(8192, 2, &vec![(8, false); components]);
            let cod = first_marker(&bytes, 0xff52);
            bytes[cod + 10..cod + 12].fill(blocks - 2);
            let (limit, states) = held_at_once(&bytes, &[0], request);
            assert_eq!((limit, states.len()), (4, 4));
            assert_eq!(states, [states[0]; 4]);
            assert_eq!(
                (bound / states[0]).min(4),
                expected,
                "{blocks} {components}"
            );
        }
        // With the sub-bands of Part 1 the last tiles would take a sixteenth,
        // and decode at once.
        for (components, expected) in [(100, 4), (2000, 2), (4000, 1)] {
            let bytes = crate::part2::decomposition::tests::empty_tiles(4, components, false);
            let (limit, states) = held_at_once(&bytes, &[0], request);
            assert_eq!(limit, 4);
            let largest = states.iter().max().unwrap();
            assert_eq!((bound / largest).min(4), expected, "{components}");
        }
    }

    /// No thread counts the packet state of tiles that others decode, and one
    /// thread, which holds one tile at a time, counts none.
    #[test]
    fn a_thread_counts_the_packet_state_of_the_tiles_it_takes() {
        let mut spec = SyntheticSpec::new(128, 128);
        spec.tile_size = Some((4, 4));
        spec.decomposition_levels = 1;
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let mut images = Vec::new();
        for threads in [1, 2, 4] {
            DECODED_TILES.with(|tiles| tiles.set(0));
            COUNTED_TILES.with(|tiles| tiles.set(0));
            let image = decode_general_part1_controlled(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request::default(),
                GeneralPart1Control::default().with_threads(threads),
            );
            images.push(image.unwrap().unwrap());
            let decoded = DECODED_TILES.with(core::cell::Cell::get);
            let counted = COUNTED_TILES.with(core::cell::Cell::get);
            assert_eq!(counted, if threads == 1 { 0 } else { decoded });
        }
        assert_eq!(images[1..], [images[0].clone(), images[0].clone()]);
    }

    /// A decode does not look through the components of a request for each
    /// component and packet, of which a tile may hold very many. The request
    /// names the components from the last to the first, and then two again.
    #[test]
    fn very_many_components_decode_in_the_order_of_the_request() {
        use crate::general_encode;

        const COMPONENTS: u16 = 16_384;
        const TILES: usize = 2;
        let sample = |component: u16, tile: usize| (usize::from(component) * 7 + tile * 31) as u8;
        let planes = (0..COMPONENTS)
            .map(|component| core::array::from_fn(|tile| sample(component, tile)))
            .collect::<Vec<[u8; TILES]>>();
        let parts = planes
            .iter()
            .map(|plane| general_encode::GeneralEncodeComponent::new(8, false, plane, TILES))
            .collect::<Vec<_>>();
        let bytes = general_encode::encode_with_markers(
            &general_encode::GeneralEncodeImage::new(TILES as u32, 1, &parts),
            &general_encode::GeneralEncodeOptions::default()
                .with_decomposition_levels(0)
                .with_component_transform(false)
                .with_tile_size(1, 1),
            &general_encode::GeneralEncodeMarkers {
                quality_layers: general_encode::GeneralEncodeLayers::Passes(&[255; 12]),
                ..general_encode::GeneralEncodeMarkers::default()
            },
        )
        .unwrap();
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let mut named = (0..COMPONENTS).rev().collect::<Vec<_>>();
        named.extend([5, 9000]);
        for threads in [1, 2] {
            let decoded = decode_general_part1_controlled(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request {
                    components: Some(&named),
                    ..GeneralPart1Request::default()
                },
                GeneralPart1Control::default().with_threads(threads),
            )
            .unwrap()
            .unwrap();
            assert_eq!(decoded.components.len(), named.len());
            for (component, plane) in named.iter().zip(&decoded.components) {
                assert_eq!(
                    plane.samples,
                    planes[usize::from(*component)],
                    "{component}"
                );
            }
        }
    }

    /// Whole-image and whole-tile requests, tile-components at odd origins,
    /// reversible components above 16 bits and tiles reconstructed in `f64`
    /// synthesise whole, and still return crops of the image-area decode.
    #[test]
    fn windowed_synthesis_stays_whole_where_it_has_no_exact_form() {
        let mut grid = SyntheticSpec::new(48, 32);
        grid.tile_size = Some((16, 16));
        grid.decomposition_levels = 2;
        grid.code_block_exponents = (2, 2);
        for irreversible in [false, true] {
            grid.irreversible = irreversible;
            let originals = components(&grid, &[(8, false)]);
            let bytes = encode(&grid, &originals);
            let region = |x0, y0, x1, y1| GeneralPart1Request {
                region: Some(ReferenceGridRect::new(x0, y0, x1, y1).unwrap()),
                ..GeneralPart1Request::default()
            };
            for (request, expected) in [
                (GeneralPart1Request::default(), 0),
                (region(16, 0, 32, 16), 0),
                (region(17, 0, 32, 16), 1),
                (region(20, 4, 36, 9), 2),
            ] {
                let windowed = windowed_syntheses(|| {
                    decode_request(&bytes, request).unwrap();
                });
                assert_eq!(windowed, expected, "{request:?}");
            }
        }

        let interior = Some(ReferenceGridRect::new(5, 6, 20, 17).unwrap());
        let assert_whole = |spec: &SyntheticSpec, formats: &[(u8, bool)]| {
            let originals = components(spec, formats);
            let windowed = windowed_syntheses(|| {
                assert_regions_match_crops(spec, &originals, GeneralPart1Request::default());
            });
            assert_eq!(windowed, 0, "{spec:?}");
            let bytes = encode(spec, &originals);
            let windowed = windowed_syntheses(|| {
                decode_request(
                    &bytes,
                    GeneralPart1Request {
                        region: interior,
                        ..GeneralPart1Request::default()
                    },
                )
                .unwrap();
            });
            assert_eq!(windowed, 0, "{spec:?}");
        };
        // Odd image origins at every retained resolution but the lowest.
        let mut odd = base();
        odd.image_origin = (1, 3);
        for irreversible in [false, true] {
            odd.irreversible = irreversible;
            assert_whole(&odd, &[(8, false)]);
        }
        // Reversible components above 16 bits.
        assert_whole(&base(), &[(24, true), (17, false)]);
        // A tile with an irreversible component above 16 bits reconstructs
        // every irreversible component in `f64`.
        assert_whole(&lossy(base()), &[(8, false), (20, true)]);
    }

    /// A tile-component synthesises windowed only when the window's storage
    /// fits within half of its coefficient plane, or within twice a small
    /// plane, so a region near the whole tile-component synthesises whole,
    /// and both return crops of the image-area decode.
    #[test]
    fn windowed_synthesis_stays_whole_where_its_storage_exceeds_the_allowance() {
        assert_eq!(window_storage_allowance(0), WINDOW_STORAGE_FLOOR);
        assert_eq!(window_storage_allowance(80_007), 160_014);
        assert_eq!(window_storage_allowance(1 << 20), 1 << 19);
        assert_eq!(window_storage_allowance((1 << 21) + 7), (1 << 20) + 3);
        let mut spec = SyntheticSpec::new(256, 256);
        spec.decomposition_levels = 3;
        for irreversible in [false, true] {
            spec.irreversible = irreversible;
            let originals = components(&spec, &[(8, false)]);
            let bytes = encode(&spec, &originals);
            let siz = parse(&bytes).unwrap().siz;
            let whole = decode_request(&bytes, GeneralPart1Request::default()).unwrap();
            for (region, expected) in [
                (ReferenceGridRect::new(96, 104, 120, 121).unwrap(), 1),
                (ReferenceGridRect::new(0, 0, 128, 128).unwrap(), 1),
                (ReferenceGridRect::new(0, 0, 192, 192).unwrap(), 0),
                (ReferenceGridRect::new(1, 1, 255, 255).unwrap(), 0),
            ] {
                let request = GeneralPart1Request {
                    region: Some(region),
                    ..GeneralPart1Request::default()
                };
                let mut part = None;
                let windowed = windowed_syntheses(|| {
                    part = Some(decode_request(&bytes, request).unwrap());
                });
                assert_eq!(windowed, expected, "{region:?}");
                assert_eq!(
                    part.unwrap(),
                    crop(&siz, &whole, &[0], region, 0),
                    "{region:?}"
                );
            }
        }
    }

    /// Fill `plane`, of `width` by `height` at the reference-grid origin,
    /// with the Mallat layout of `levels` decomposition levels whose band
    /// samples take magnitude `peak` in the sign pattern `sign`.
    fn fill_bands<T: Copy + core::ops::Neg<Output = T>>(
        plane: &mut [T],
        width: usize,
        peak: T,
        sign: impl Fn(usize, usize) -> bool,
    ) {
        for (index, sample) in plane.iter_mut().enumerate() {
            *sample = if sign(index % width, index / width) {
                peak
            } else {
                -peak
            };
        }
    }

    /// The largest equal band peak for which `fits` holds over `levels`
    /// levels.
    fn largest_fitting_peak(levels: usize, fits: fn(&[[f64; 4]]) -> bool) -> f64 {
        let (mut low, mut high) = (0.0_f64, 2.0_f64.powi(110));
        for _ in 0..200 {
            let middle = (low + high) / 2.0;
            if fits(&alloc::vec![[middle; 4]; levels + 1]) {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Whole-plane synthesis of coefficients at the largest magnitude the
    /// bounds admit neither overflows nor produces a non-finite sample, in
    /// any of several sign patterns, the unchecked reversible synthesis then
    /// gives the checked one's samples, and the bounds refuse what cannot be
    /// bounded.
    #[test]
    fn synthesis_bounds_admit_only_planes_whose_synthesis_succeeds() {
        let patterns: [fn(usize, usize) -> bool; 5] = [
            |_, _| true,
            |_, _| false,
            |x, y| (x + y) % 2 == 0,
            |x, _| x % 2 == 0,
            |x, y| (x / 3 + y / 2) % 2 == 1,
        ];
        let (width, height) = (23_usize, 19_usize);
        for levels in [1_usize, 3, 5] {
            let dimensions: Vec<(usize, usize)> = (1..=levels)
                .map(|resolution| {
                    let scale = 1 << (levels - resolution);
                    (width.div_ceil(scale), height.div_ceil(scale))
                })
                .collect();
            let peak = largest_fitting_peak(levels, reversible_synthesis_fits);
            assert!(peak > 1e6, "{levels} levels: {peak}");
            for sign in patterns {
                let mut plane = alloc::vec![0_i32; width * height];
                fill_bands(&mut plane, width, peak as i32, sign);
                let mut bounded = plane.clone();
                let mut scratch = Vec::new();
                for &(level_width, level_height) in &dimensions {
                    let config = transform::Reversible53Config {
                        width: level_width,
                        height: level_height,
                        stride: width,
                        edges: transform::Reversible53Edges::from_tile_origin(
                            0,
                            0,
                            level_width,
                            level_height,
                        ),
                        sample_range: transform::ComponentSampleRange::signed(32),
                    };
                    scratch.clear();
                    scratch.resize(config.scratch_len(), 0);
                    transform::inverse_reversible_5_3(&mut plane, config, &mut scratch)
                        .unwrap_or_else(|error| panic!("{levels} levels at {peak}: {error:?}"));
                    transform::inverse_reversible_5_3_bounded(&mut bounded, config, &mut scratch)
                        .unwrap();
                    assert_eq!(bounded, plane, "{levels} levels at {peak}");
                }
            }

            let peak = largest_fitting_peak(levels, irreversible_synthesis_fits);
            assert!(peak > 1e20, "{levels} levels: {peak}");
            for sign in patterns {
                let mut plane = alloc::vec![0_f32; width * height];
                fill_bands(&mut plane, width, peak as f32, sign);
                let mut scratch = Vec::new();
                for &(level_width, level_height) in &dimensions {
                    let config = transform::Irreversible97Config {
                        width: level_width,
                        height: level_height,
                        stride: width,
                        edges: transform::Irreversible97Edges::from_tile_origin(
                            0,
                            0,
                            level_width,
                            level_height,
                        ),
                    };
                    scratch.clear();
                    scratch.resize(config.scratch_len(), 0.0);
                    transform::inverse_irreversible_9_7(&mut plane, config, &mut scratch)
                        .unwrap_or_else(|error| panic!("{levels} levels at {peak}: {error:?}"));
                }
            }
        }

        // Beyond the bounds, and for bands no bound holds.
        let at = |peak: f64| [[peak; 4]; 2];
        assert!(!reversible_synthesis_fits(&at(f64::from(i32::MAX) / 4.0)));
        assert!(!irreversible_synthesis_fits(&at(1e30)));
        for unbounded in [f64::INFINITY, f64::NAN] {
            assert!(!reversible_synthesis_fits(&at(unbounded)));
            assert!(!irreversible_synthesis_fits(&at(unbounded)));
        }
        assert!(!reversible_synthesis_fits(&[]));
        assert!(reversible_synthesis_fits(&[[1e9, 0.0, 0.0, 0.0]]));
    }

    #[test]
    fn region_decomposition_levels_count_only_the_tiles_the_region_meets() {
        // Tile 2, columns 32 to 36 of the first tile row, has one level and
        // the others three.
        let mut spec = base();
        spec.tile_size = Some((16, 16));
        let mut coding = base();
        coding.tile_size = Some((16, 16));
        coding.decomposition_levels = 1;
        let mut entry = SyntheticTileOverride::new(2, coding);
        entry.cod = true;
        spec.tile_overrides = vec![entry];
        let originals = components(&spec, &[(8, false)]);
        let bytes = encode(&spec, &originals);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let levels = |region: Option<ReferenceGridRect>| {
            general_part1_decomposition_levels(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request {
                    region,
                    discard_levels: 2,
                    ..GeneralPart1Request::default()
                },
            )
        };
        let rect = |x0, y0, x1, y1| Some(ReferenceGridRect::new(x0, y0, x1, y1).unwrap());
        assert_eq!(levels(None).unwrap(), 1);
        for (region, expected) in [
            (rect(0, 0, 16, 16), 3),
            (rect(30, 4, 33, 8), 1),
            (rect(32, 0, 37, 16), 1),
            (rect(16, 16, 37, 29), 3),
            (rect(0, 0, 37, 29), 1),
        ] {
            assert_eq!(levels(region).unwrap(), expected, "{region:?}");
            // A region decodes at a reduction of up to those levels, and
            // not beyond.
            for discard_levels in [expected, expected + 1] {
                let decoded = decode_request(
                    &bytes,
                    GeneralPart1Request {
                        region,
                        discard_levels,
                        ..GeneralPart1Request::default()
                    },
                );
                let empty = ReducedWindow::new(region.unwrap(), 1, 1, discard_levels)
                    .unwrap()
                    .is_empty();
                assert_eq!(
                    decoded.is_ok(),
                    discard_levels == expected && !empty,
                    "{region:?} at {discard_levels}: {decoded:?}"
                );
            }
        }
        // A region outside the image area is refused as its decode is.
        assert!(levels(rect(0, 0, 38, 8)).is_err());
    }

    /// The codestream of the first quality layer of `bytes`: a copy whose
    /// COD signals one layer and whose tile-parts end before the first
    /// packet of the second layer. It needs one tile-part per tile, LRCP
    /// progression and SOP markers, whose packet sequence numbers (A.8.1)
    /// locate that packet: the layer's `packets_per_layer` packets come first
    /// in each tile (B.12.1.1). Packet headers depend only on earlier layers
    /// (B.10), so the copy is a conforming one-layer codestream.
    fn first_layer_oracle(bytes: &[u8], packets_per_layer: u16) -> Vec<u8> {
        let first_sot = bytes
            .windows(2)
            .position(|pair| pair == [0xff, 0x90])
            .unwrap();
        let mut oracle = bytes[..first_sot].to_vec();
        let cod = oracle
            .windows(2)
            .position(|pair| pair == [0xff, 0x52])
            .unwrap();
        assert_eq!(oracle[cod + 5], 0, "LRCP progression expected");
        assert_eq!(u16::from_be_bytes([oracle[cod + 6], oracle[cod + 7]]), 2);
        oracle[cod + 6..cod + 8].copy_from_slice(&1_u16.to_be_bytes());
        let mut at = first_sot;
        while bytes[at..at + 2] == [0xff, 0x90] {
            let length = u32::from_be_bytes(bytes[at + 6..at + 10].try_into().unwrap());
            let part = &bytes[at..at + usize::try_from(length).unwrap()];
            let body = part
                .windows(2)
                .position(|pair| pair == [0xff, 0x93])
                .unwrap()
                + 2;
            let second_layer = part[body..]
                .windows(6)
                .position(|sop| {
                    sop[..4] == [0xff, 0x91, 0, 4]
                        && u16::from_be_bytes([sop[4], sop[5]]) == packets_per_layer
                })
                .map(|offset| body + offset)
                .unwrap();
            let mut kept = part[..second_layer].to_vec();
            kept[6..10].copy_from_slice(&u32::try_from(second_layer).unwrap().to_be_bytes());
            oracle.extend_from_slice(&kept);
            at += part.len();
        }
        assert_eq!(&bytes[at..], [0xff, 0xd9]);
        oracle.extend_from_slice(&[0xff, 0xd9]);
        oracle
    }

    /// A layer limit on a multi-tile, multi-component codestream decodes, in
    /// every region, reduction and component selection, as the independent
    /// first-layer codestream decodes without one.
    #[test]
    fn multitile_component_layer_limits_match_the_first_layer_codestream() {
        let formats = [(8, false), (8, false), (8, false)];
        for irreversible in [false, true] {
            for component_transform in [false, true] {
                let mut spec = SyntheticSpec::new(64, 48);
                spec.tile_size = Some((24, 20));
                spec.decomposition_levels = 2;
                spec.code_block_exponents = (3, 3);
                spec.layers = 2;
                spec.sop = true;
                spec.irreversible = irreversible;
                spec.component_transform = component_transform;
                let originals = components(&spec, &formats);
                let bytes = encode(&spec, &originals);
                // Three components of three resolutions with one precinct.
                let oracle = first_layer_oracle(&bytes, 9);
                let siz = parse(&bytes).unwrap().siz;
                assert_ne!(
                    decode_request(&bytes, GeneralPart1Request::default()).unwrap(),
                    decode_request(&oracle, GeneralPart1Request::default()).unwrap()
                );
                let reversed = [2, 0];
                for selection in [None, Some(&reversed[..])] {
                    for discard_levels in 0..=spec.decomposition_levels {
                        for region in
                            core::iter::once(None).chain(regions(&siz).into_iter().map(Some))
                        {
                            let request = GeneralPart1Request {
                                components: selection,
                                discard_levels,
                                region,
                                ..GeneralPart1Request::default()
                            };
                            let context = alloc::format!("{request:?} of {spec:?}");
                            let expected = decode_request(&oracle, request);
                            let limited = decode_request(
                                &bytes,
                                GeneralPart1Request {
                                    max_layers: Some(1),
                                    ..request
                                },
                            );
                            match (limited, expected) {
                                (Ok(limited), Ok(expected)) => {
                                    assert_eq!(limited, expected, "{context}");
                                }
                                (Err(_), Err(_)) => {}
                                (limited, expected) => {
                                    panic!("{context}: {limited:?} against {expected:?}")
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Culling leaves the coefficients of unneeded code-blocks at zero,
    /// which a complete decode would not, so the synthesis that the culled
    /// decode checks against `i32` must not overflow where the complete one
    /// does not. At 16 bits or fewer it cannot: extreme reversible samples
    /// alternating between the ends of their range decode in every region
    /// as crops of the complete decode.
    #[test]
    fn culled_regions_of_extreme_16_bit_reversible_components_equal_crops() {
        let mut spec = SyntheticSpec::new(40, 36);
        spec.tile_size = Some((24, 20));
        spec.decomposition_levels = 5;
        spec.code_block_exponents = (2, 2);
        let extreme = |signed: bool, phase: u32| {
            let (width, height) = spec.component_dimensions(0);
            let (low, high) = if signed {
                (-(1_i64 << 15), (1_i64 << 15) - 1)
            } else {
                (0, (1_i64 << 16) - 1)
            };
            SyntheticComponent {
                bits_per_sample: 16,
                signed,
                samples: (0..height)
                    .flat_map(|y| {
                        (0..width).map(move |x| {
                            if (x + y + phase).is_multiple_of(2) {
                                low
                            } else {
                                high
                            }
                        })
                    })
                    .collect(),
            }
        };
        let originals = [extreme(false, 0), extreme(true, 1)];
        const { assert!(MAX_NARROW_PRECISION >= 16) };
        assert_regions_match_crops(&spec, &originals, GeneralPart1Request::default());
    }

    #[test]
    fn a_region_reads_only_the_tiles_and_code_blocks_it_needs() {
        let mut spec = base();
        spec.width = 64;
        spec.height = 64;
        spec.tile_size = Some((32, 32));
        spec.code_block_exponents = (2, 2);
        for irreversible in [false, true] {
            spec.irreversible = irreversible;
            let originals = components(&spec, &[(8, false)]);
            let bytes = encode(&spec, &originals);
            let counts = |region: Option<ReferenceGridRect>| {
                DECODED_TILES.with(|tiles| tiles.set(0));
                DECODED_CODE_BLOCKS.with(|blocks| blocks.set(0));
                decode_request(
                    &bytes,
                    GeneralPart1Request {
                        region,
                        ..GeneralPart1Request::default()
                    },
                )
                .unwrap();
                (
                    DECODED_TILES.with(core::cell::Cell::get),
                    DECODED_CODE_BLOCKS.with(core::cell::Cell::get),
                )
            };
            let (tiles, blocks) = counts(None);
            assert_eq!(tiles, 4);
            // A 4 by 4 region inside one tile.
            let (region_tiles, region_blocks) =
                counts(Some(ReferenceGridRect::new(40, 8, 44, 12).unwrap()));
            assert_eq!(region_tiles, 1);
            assert!(
                region_blocks * 8 < blocks,
                "{region_blocks} of {blocks} code-blocks"
            );
            // A region across the four tiles' common corner reads all four.
            let (corner_tiles, _) = counts(Some(ReferenceGridRect::new(31, 31, 33, 33).unwrap()));
            assert_eq!(corner_tiles, 4);
        }
    }

    #[test]
    fn regions_outside_the_image_or_without_samples_are_refused() {
        let mut spec = base();
        spec.image_origin = (4, 4);
        spec.sampling = vec![(2, 2)];
        let originals = components(&spec, &[(8, false)]);
        let bytes = encode(&spec, &originals);
        for (region, discard_levels) in [
            (ReferenceGridRect::new(0, 0, 8, 8).unwrap(), 0),
            (ReferenceGridRect::new(30, 20, 42, 34).unwrap(), 0),
            // Odd columns of a component with separation two hold no
            // sample of it.
            (ReferenceGridRect::new(7, 7, 8, 8).unwrap(), 0),
            (ReferenceGridRect::new(9, 9, 12, 12).unwrap(), 2),
        ] {
            match decode_request(
                &bytes,
                GeneralPart1Request {
                    region: Some(region),
                    discard_levels,
                    ..GeneralPart1Request::default()
                },
            ) {
                Err(CodestreamError::InvalidMarker { .. }) => {}
                other => panic!("{region:?} at {discard_levels}: {other:?}"),
            }
        }
    }

    #[test]
    fn included_coding_passes_without_bytes_decode_under_layer_limits() {
        // The synthetic encoder can place the first coding passes of a small
        // code-block in a layer before any of their bytes, so a layer limit
        // leaves passes without bytes (B.10.7.1, PDF page 93). They decode
        // through the end-of-data fill (C.3.4, PDF page 117).
        let mut spec = base();
        spec.image_origin = (2, 1);
        spec.tile_size = Some((20, 13));
        spec.code_block_exponents = (2, 2);
        spec.component_transform = true;
        let originals = components(&spec, &[(8, false), (8, false), (8, false), (10, true)]);
        let bytes = encode(&spec, &originals);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        let mut filled = 0;
        for layers in 1..=spec.layers {
            let request = GeneralPart1Request {
                max_layers: Some(layers),
                ..GeneralPart1Request::default()
            };
            EMPTY_SEGMENT_CODE_BLOCKS.with(|blocks| blocks.set(0));
            let serial = decode_request(&bytes, request)
                .unwrap_or_else(|error| panic!("{layers} layers: {error}"));
            filled += EMPTY_SEGMENT_CODE_BLOCKS.with(core::cell::Cell::get);
            for threads in [2, 3] {
                let threaded = decode_general_part1_controlled(
                    &bytes,
                    &parsed,
                    &admission,
                    request,
                    GeneralPart1Control::default().with_threads(threads),
                )
                .unwrap()
                .unwrap();
                assert_eq!(threaded, serial, "{layers} layers on {threads} threads");
            }
            assert_regions_match_crops(&spec, &originals, request);
        }
        assert!(filled > 0);
        assert_round_trip(&spec, &[(8, false), (8, false), (8, false), (10, true)]);
    }

    #[test]
    fn refused_tile_workers_lower_parallelism_without_failing() {
        let mut spec = base();
        spec.image_origin = (2, 1);
        spec.tile_size = Some((20, 13));
        let originals = components(&spec, &[(8, false), (10, true)]);
        let bytes = encode(&spec, &originals);
        let parsed = parse(&bytes).unwrap();
        let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
        assert!(admission.tiles.len() > 4);
        let serial = decode_request(&bytes, GeneralPart1Request::default()).unwrap();
        for (threads, granted) in [(4, 0), (4, 1), (4, 2), (2, 0)] {
            threads::GRANTED_THREADS.with(|workers| workers.set(granted));
            let threaded = decode_general_part1_controlled(
                &bytes,
                &parsed,
                &admission,
                GeneralPart1Request::default(),
                GeneralPart1Control::default().with_threads(threads),
            );
            threads::GRANTED_THREADS.with(|workers| workers.set(usize::MAX));
            // The first refusal ends the spawning; the calling thread and
            // the workers already granted decode every tile.
            let refused = threads::REFUSED_THREADS.with(core::cell::Cell::get);
            assert_eq!(refused, 1, "{threads} threads, {granted} granted");
            assert_eq!(threaded.unwrap().unwrap(), serial, "{threads} threads");
        }
    }

    /// What one controlled decode returned and how it used its threads.
    struct ThreadedDecode {
        result: Result<Option<DecodedImage>>,
        peak: usize,
        code_blocks: usize,
        shared_code_block_passes: usize,
        shared_levels: usize,
        shared_sample_passes: usize,
    }

    /// Decode `request` of `bytes` on `threads` threads, splitting the work
    /// of each tile among spare threads however little there is when `fine`
    /// is true.
    fn decode_on_threads(
        bytes: &[u8],
        request: GeneralPart1Request<'_>,
        threads: usize,
        fine: bool,
    ) -> ThreadedDecode {
        let parsed = parse(bytes).unwrap();
        let admission = plan_general_part1_codestream(bytes, &parsed).unwrap();
        DECODED_CODE_BLOCKS.with(|blocks| blocks.set(0));
        threads::SHARED_CODE_BLOCK_PASSES.with(|passes| passes.set(0));
        threads::SHARED_LEVELS.with(|levels| levels.set(0));
        threads::SHARED_SAMPLE_PASSES.with(|passes| passes.set(0));
        threads::FINE_GRAIN.with(|grain| grain.set(fine));
        let result = decode_general_part1_controlled(
            bytes,
            &parsed,
            &admission,
            request,
            GeneralPart1Control::default().with_threads(threads),
        );
        threads::FINE_GRAIN.with(|grain| grain.set(false));
        ThreadedDecode {
            result,
            peak: threads::PEAK_THREADS.with(core::cell::Cell::get),
            code_blocks: DECODED_CODE_BLOCKS.with(core::cell::Cell::get),
            shared_code_block_passes: threads::SHARED_CODE_BLOCK_PASSES.with(core::cell::Cell::get),
            shared_levels: threads::SHARED_LEVELS.with(core::cell::Cell::get),
            shared_sample_passes: threads::SHARED_SAMPLE_PASSES.with(core::cell::Cell::get),
        }
    }

    /// Tiled decodes running at once on rayon's global pool, more of them
    /// than it has threads, each with a budget that gives it a tile worker
    /// and a thread to spare, all finish with the serial decode's samples. A
    /// pool thread waiting for its decode's tile worker cannot run the
    /// pool's jobs, so a tile worker never waits for them.
    #[cfg(feature = "parallel")]
    #[test]
    fn concurrent_tiled_decodes_on_the_pool_finish() {
        use rayon::iter::{IntoParallelIterator, ParallelIterator};
        let mut spec = base();
        spec.width = 128;
        spec.height = 64;
        spec.code_block_exponents = (2, 2);
        spec.tile_size = Some((64, 64));
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let siz = parse(&bytes).unwrap().siz;
        assert_eq!(
            (siz.tile_count_x().unwrap(), siz.tile_count_y().unwrap()),
            (2, 1)
        );
        let serial = decode_on_threads(&bytes, GeneralPart1Request::default(), 1, false)
            .result
            .unwrap()
            .unwrap();
        let decodes = 8 * rayon::current_num_threads();
        let (sender, receiver) = std::sync::mpsc::channel();
        // A decode that never finishes leaves this thread behind and fails
        // the test by its timeout.
        std::thread::spawn(move || {
            let decoded: Vec<_> = (0..decodes)
                .into_par_iter()
                .map(|_| decode_on_threads(&bytes, GeneralPart1Request::default(), 3, true).result)
                .collect();
            let _ = sender.send(decoded);
        });
        let decoded = receiver
            .recv_timeout(std::time::Duration::from_secs(120))
            .expect("concurrent tiled decodes did not finish");
        assert_eq!(decoded.len(), decodes);
        for result in decoded {
            assert_eq!(result.unwrap().unwrap(), serial);
        }
    }

    /// Thread counts compared with the serial decode: fewer and more than
    /// the tiles of the tiled images, and the built-in cap.
    const THREAD_COUNTS: [usize; 6] = [2, 3, 4, 5, 8, 64];

    /// One tile or many, with or without a component transform, at sizes
    /// that give every level several code-blocks, rows and columns.
    fn threading_specs(irreversible: bool, style: u8) -> Vec<(SyntheticSpec, Vec<(u8, bool)>)> {
        let mut single = base();
        single.width = 61;
        single.height = 47;
        single.code_block_exponents = (2, 2);
        single.irreversible = irreversible;
        let mut tiled = single.clone();
        tiled.image_origin = (3, 2);
        tiled.tile_size = Some((24, 17));
        let mut transformed = single.clone();
        transformed.image_origin = (1, 1);
        transformed.component_transform = true;
        [
            (single.clone(), vec![(8, false), (12, true)]),
            // Above 16 bits: checked `i32` 5-3 and `f64` 9-7 synthesis.
            (single, vec![(20, true)]),
            (tiled, vec![(8, false), (10, true)]),
            (transformed, vec![(8, false), (8, false), (8, false)]),
        ]
        .into_iter()
        .map(|(spec, formats)| (with_style(&spec, style), formats))
        .collect()
    }

    /// Decodes that share tiles, code-blocks and synthesis levels among
    /// threads equal the serial decode bit for bit at every thread count,
    /// for classic and HT code-blocks, both wavelet transforms, samples
    /// above 16 bits, tiled images, a component transform, regions and
    /// reductions; they decode every code-block the serial decode decodes,
    /// and never use more threads than the limit. A one-tile image shares
    /// its code-blocks, its synthesis levels, its reversible component
    /// transform and the packing of each reversible component whenever
    /// threads are spare.
    #[test]
    fn threaded_decodes_equal_serial_decodes_bit_for_bit() {
        let mut shared = 0;
        for style in [0, HT] {
            for irreversible in [false, true] {
                for (spec, formats) in threading_specs(irreversible, style) {
                    let bytes = encode(&spec, &components(&spec, &formats));
                    let single_tile = spec.tile_size.is_none();
                    let image = parse(&bytes).unwrap().siz.image_reference_rect().unwrap();
                    let region = ReferenceGridRect::new(
                        image.x0() + 5,
                        image.y0() + 3,
                        image.x1() - 9,
                        image.y1() - 4,
                    )
                    .unwrap();
                    for (discard_levels, region) in
                        [(0, None), (1, None), (0, Some(region)), (2, Some(region))]
                    {
                        let request = GeneralPart1Request {
                            discard_levels,
                            region,
                            ..GeneralPart1Request::default()
                        };
                        let serial = decode_on_threads(&bytes, request, 1, false);
                        let expected = serial.result.as_ref().unwrap().as_ref().unwrap();
                        assert_eq!(serial.peak, 1);
                        for threads in THREAD_COUNTS {
                            let context =
                                alloc::format!("{threads} threads, {request:?}, {spec:?}");
                            let threaded = decode_on_threads(&bytes, request, threads, true);
                            assert_eq!(
                                threaded.result.as_ref().unwrap().as_ref(),
                                Some(expected),
                                "{context}"
                            );
                            assert!(threaded.peak <= threads, "{context}");
                            if single_tile {
                                assert_eq!(threaded.code_blocks, serial.code_blocks, "{context}");
                                assert!(threaded.peak > 1, "{context}");
                                assert!(threaded.shared_code_block_passes > 0, "{context}");
                                if region.is_none() {
                                    assert!(threaded.shared_levels > 0, "{context}");
                                    // Spare threads set the planes of
                                    // several components to zero.
                                    let fills = usize::from(formats.len() > 1);
                                    assert_eq!(
                                        threaded.shared_sample_passes,
                                        fills
                                            + if irreversible {
                                                0
                                            } else {
                                                // Wider components pack serially.
                                                formats
                                                    .iter()
                                                    .filter(|(bits, _)| {
                                                        *bits <= MAX_NARROW_PRECISION
                                                    })
                                                    .count()
                                                    + usize::from(spec.component_transform)
                                            },
                                        "{context}"
                                    );
                                }
                                shared += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(shared > 0);
    }

    /// At the built-in grain, without the test-only fine grain, a one-tile
    /// image large enough to give each thread eight code-blocks and a level
    /// 65,536 samples shares its code-blocks and synthesis levels among
    /// threads, decodes every code-block the serial decode decodes, and
    /// equals the serial decode.
    #[test]
    fn decodes_share_work_among_threads_at_the_built_in_grain() {
        for irreversible in [false, true] {
            let mut spec = base();
            spec.width = 512;
            spec.height = 512;
            spec.irreversible = irreversible;
            let bytes = encode(&spec, &components(&spec, &[(8, false)]));
            let request = GeneralPart1Request::default();
            let serial = decode_on_threads(&bytes, request, 1, false);
            let threaded = decode_on_threads(&bytes, request, 3, false);
            assert!(serial.result.as_ref().unwrap().is_some());
            assert_eq!(threaded.result, serial.result);
            assert_eq!(threaded.code_blocks, serial.code_blocks);
            assert!(threaded.peak > 1 && threaded.peak <= 3);
            assert!(threaded.shared_code_block_passes > 0);
            assert!(threaded.shared_levels > 0);
        }
    }

    /// Bytes after each row of a caller-owned test target.
    const ROW_PADDING: usize = 3;

    /// Every byte of a caller-owned test target before a decode.
    const SENTINEL: u8 = 0x5a;

    /// One plane of a caller-owned test target: width, height, row stride
    /// and length in bytes.
    type PlaneShape = (u32, u32, usize, usize);

    /// Each selected position's window width, height and packed sample
    /// bytes for `request` of `bytes`, in request order.
    fn output_layout(bytes: &[u8], request: GeneralPart1Request<'_>) -> Vec<(u32, u32, usize)> {
        let parsed = parse(bytes).unwrap();
        let admission = plan_general_part1_codestream(bytes, &parsed).unwrap();
        let resolved = resolve_request(&parsed, admission.admitted_tiles(), request).unwrap();
        resolved
            .selected
            .iter()
            .map(|index| {
                let slot = resolved.outputs.binary_search(index).unwrap();
                let (width, height) = resolved.windows[slot].dimensions().unwrap();
                let component = &parsed.siz.components[usize::from(*index)];
                (
                    u32::try_from(width).unwrap(),
                    u32::try_from(height).unwrap(),
                    sample_bytes(component),
                )
            })
            .collect()
    }

    /// Padded planes for `layout`, one per position, or one interleaved
    /// plane of every position's samples when `interleaved` is true.
    fn padded_shapes(layout: &[(u32, u32, usize)], interleaved: bool) -> Vec<PlaneShape> {
        let shape = |width: u32, height: u32, unit: usize| {
            let stride = width as usize * unit + ROW_PADDING;
            (width, height, stride, stride * height as usize)
        };
        if interleaved {
            let (width, height, unit) = layout[0];
            vec![shape(width, height, unit * layout.len())]
        } else {
            layout
                .iter()
                .map(|(width, height, unit)| shape(*width, *height, *unit))
                .collect()
        }
    }

    /// Decode `request` of `bytes` into planes of `shapes`, filled with
    /// [`SENTINEL`] first, under a target that describes the image as
    /// `description` (width, height, precision, signedness); return the
    /// result and the planes' bytes.
    fn write_into(
        bytes: &[u8],
        request: GeneralPart1Request<'_>,
        control: GeneralPart1Control<'_>,
        description: (u32, u32, u8, bool),
        shapes: &[PlaneShape],
        interleaved: bool,
    ) -> (Result<GeneralPart1Written>, Vec<Vec<u8>>) {
        let parsed = parse(bytes).unwrap();
        let admission = plan_general_part1_codestream(bytes, &parsed).unwrap();
        let mut buffers = shapes
            .iter()
            .map(|(_, _, _, len)| vec![SENTINEL; *len])
            .collect::<Vec<_>>();
        let mut planes = buffers
            .iter_mut()
            .zip(shapes)
            .map(
                |(samples, (width, height, stride_bytes, _))| GeneralPart1PlaneMut {
                    samples,
                    stride_bytes: *stride_bytes,
                    width: *width,
                    height: *height,
                },
            )
            .collect::<Vec<_>>();
        let rows = if interleaved {
            GeneralPart1Rows::Interleaved(planes.remove(0))
        } else {
            GeneralPart1Rows::Planes(&mut planes)
        };
        let (width, height, bits_per_sample, signed) = description;
        let target = GeneralPart1Target {
            width,
            height,
            bits_per_sample,
            signed,
            rows,
        };
        let result = decode_general_part1_controlled_into(
            bytes, &parsed, &admission, request, control, target,
        );
        drop(planes);
        (result, buffers)
    }

    /// The image description of `image`, as a target gives it.
    fn description(image: &DecodedImage) -> (u32, u32, u8, bool) {
        (
            image.width,
            image.height,
            image.bits_per_sample,
            image.signed,
        )
    }

    /// Assert that `buffers`, written through planes of `shapes`, hold
    /// `image`'s samples in their rows, interleaved into one plane when
    /// `interleaved` is true, and that no byte between rows was written.
    fn assert_rows(
        buffers: &[Vec<u8>],
        shapes: &[PlaneShape],
        layout: &[(u32, u32, usize)],
        image: &DecodedImage,
        interleaved: bool,
        context: &str,
    ) {
        for (plane, (buffer, (width, height, stride, _))) in buffers.iter().zip(shapes).enumerate()
        {
            for (row, bytes) in buffer.chunks(*stride).take(*height as usize).enumerate() {
                let (written, padding) = bytes.split_at(*stride - ROW_PADDING);
                assert!(padding.iter().all(|byte| *byte == SENTINEL), "{context}");
                let expected = if interleaved {
                    let mut pixels = Vec::new();
                    for x in 0..*width as usize {
                        for (component, (_, _, unit)) in image.components.iter().zip(layout) {
                            let start = (row * *width as usize + x) * unit;
                            pixels.extend_from_slice(&component.samples[start..start + unit]);
                        }
                    }
                    pixels
                } else {
                    let length = written.len();
                    image.components[plane].samples[row * length..(row + 1) * length].to_vec()
                };
                assert_eq!(written, expected, "{context} plane {plane} row {row}");
            }
        }
    }

    /// Images whose direct writes are compared with the owned decode: the
    /// threading images, a component transform of 12-bit samples, and
    /// subsampled components at odd origins across a tile grid.
    fn direct_write_specs(style: u8) -> Vec<(SyntheticSpec, Vec<(u8, bool)>)> {
        let mut specs = threading_specs(false, style);
        specs.extend(threading_specs(true, style));
        let mut subsampled = base();
        subsampled.width = 45;
        subsampled.height = 31;
        subsampled.image_origin = (3, 5);
        subsampled.tile_origin = (1, 2);
        subsampled.tile_size = Some((16, 12));
        subsampled.sampling = vec![(1, 1), (2, 1), (1, 3)];
        specs.push((
            with_style(&subsampled, style),
            vec![(8, false), (12, true), (8, false)],
        ));
        specs
    }

    /// Requests compared for an image: whole,
    /// reduced, a region, a reduced region, and reordered and repeated
    /// components.
    fn direct_write_requests(
        image: ReferenceGridRect,
        selections: &[Vec<u16>],
    ) -> Vec<GeneralPart1Request<'_>> {
        let region = ReferenceGridRect::new(
            image.x0() + 5,
            image.y0() + 3,
            image.x1() - 9,
            image.y1() - 4,
        )
        .unwrap();
        let mut requests = Vec::new();
        for (discard_levels, region) in [(0, None), (1, None), (0, Some(region)), (2, Some(region))]
        {
            for components in core::iter::once(None).chain(
                selections
                    .iter()
                    .map(|selection| Some(selection.as_slice())),
            ) {
                requests.push(GeneralPart1Request {
                    components,
                    discard_levels,
                    region,
                    ..GeneralPart1Request::default()
                });
            }
        }
        requests
    }

    /// A decode into caller-owned rows writes, planar or interleaved, the
    /// owned decode's samples byte for byte, at every thread count, for
    /// classic and HT code-blocks, both wavelets, samples above 16 bits,
    /// tiled and subsampled images, regions, reductions and reordered or
    /// repeated components; it reports the owned decode's work, writes no
    /// byte between rows, and refuses what the owned decode refuses
    /// without writing.
    #[test]
    fn direct_writes_equal_owned_decodes() {
        let (mut planar, mut interleaved_writes) = (0, 0);
        for style in [0, HT] {
            for (spec, formats) in direct_write_specs(style) {
                let bytes = encode(&spec, &components(&spec, &formats));
                let parsed = parse(&bytes).unwrap();
                let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
                let image = parsed.siz.image_reference_rect().unwrap();
                let count = u16::try_from(formats.len()).unwrap();
                let selections = if count > 1 {
                    vec![vec![count - 1, 0], vec![0, count - 1, 0]]
                } else {
                    vec![vec![0, 0]]
                };
                for request in direct_write_requests(image, &selections) {
                    let owned = decode_admitted_controlled(
                        &bytes,
                        &parsed,
                        admission.admitted_tiles(),
                        request,
                        TilePayloads::Input,
                        GeneralPart1Control::default(),
                        None,
                    );
                    let Ok(Some((expected, work))) = owned else {
                        // A refused request writes nothing and refuses alike.
                        let layout = output_layout(&bytes, request);
                        let shapes = padded_shapes(&layout, false);
                        let (result, buffers) = write_into(
                            &bytes,
                            request,
                            GeneralPart1Control::default(),
                            (0, 0, 0, false),
                            &shapes,
                            false,
                        );
                        assert_eq!(result.err(), owned.err(), "{request:?}");
                        assert!(buffers.iter().flatten().all(|byte| *byte == SENTINEL));
                        continue;
                    };
                    let layout = output_layout(&bytes, request);
                    let uniform = layout.iter().all(|shape| *shape == layout[0]);
                    for threads in [1, 3, 8] {
                        let control = GeneralPart1Control::default().with_threads(threads);
                        for interleaved in [false, true] {
                            if interleaved && !uniform {
                                continue;
                            }
                            let context =
                                alloc::format!("{threads} {interleaved} {request:?} {spec:?}");
                            let shapes = padded_shapes(&layout, interleaved);
                            let (result, buffers) = write_into(
                                &bytes,
                                request,
                                control,
                                description(&expected),
                                &shapes,
                                interleaved,
                            );
                            assert_eq!(result, Ok(GeneralPart1Written::Written(work)), "{context}");
                            assert_rows(
                                &buffers,
                                &shapes,
                                &layout,
                                &expected,
                                interleaved,
                                &context,
                            );
                            if interleaved {
                                interleaved_writes += 1;
                            } else {
                                planar += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            planar > 100 && interleaved_writes > 50,
            "{planar} {interleaved_writes}"
        );
    }

    /// Code-blocks packed as they are placed give the samples, and report
    /// the work, that packing the plane gives: below 8 bits, 9 to 15 bits,
    /// 16 bits and signed samples, a one-by-one image and the lowest band of
    /// a reduction, for classic and HT code-blocks.
    #[test]
    fn packing_as_placed_equals_packing_the_plane() {
        let mut whole = SyntheticSpec::new(37, 29);
        whole.decomposition_levels = 0;
        whole.code_block_exponents = (3, 2);
        let mut single = whole.clone();
        (single.width, single.height) = (1, 1);
        let reduced = base();
        let formats = [
            (4, false),
            (7, true),
            (9, false),
            (12, true),
            (15, false),
            (16, false),
            (16, true),
        ];
        let mut compared = 0;
        for style in [0, HT] {
            for (spec, discard_levels) in [(&whole, 0), (&single, 0), (&reduced, 3)] {
                let spec = with_style(spec, style);
                for format in formats {
                    let bytes = encode(&spec, &components(&spec, &[format]));
                    let parsed = parse(&bytes).unwrap();
                    let admission = plan_general_part1_codestream(&bytes, &parsed).unwrap();
                    let request = GeneralPart1Request {
                        discard_levels,
                        ..GeneralPart1Request::default()
                    };
                    let decode = |pack: bool| {
                        PACK_AS_PLACED.with(|cell| cell.set(pack));
                        PACKED_AS_PLACED.with(|cell| cell.set(0));
                        let decoded = decode_admitted_controlled(
                            &bytes,
                            &parsed,
                            admission.admitted_tiles(),
                            request,
                            TilePayloads::Input,
                            GeneralPart1Control::default().with_threads(1),
                            None,
                        );
                        PACK_AS_PLACED.with(|cell| cell.set(true));
                        (
                            decoded.unwrap().unwrap(),
                            PACKED_AS_PLACED.with(core::cell::Cell::get),
                        )
                    };
                    let context = alloc::format!("{style} {discard_levels} {format:?} {spec:?}");
                    let (as_placed, packed) = decode(true);
                    let (from_plane, unpacked) = decode(false);
                    assert_eq!((packed, unpacked), (1, 0), "{context}");
                    assert_eq!(as_placed, from_plane, "{context}");
                    compared += 1;
                }
            }
        }
        assert_eq!(compared, 42);
    }

    /// A target that does not hold the output exactly as the owned decode
    /// describes it is reported before any code-block is decoded, and
    /// nothing is written to it.
    #[test]
    fn mismatched_targets_are_reported_before_decoding() {
        let (spec, formats) = direct_write_specs(0).pop().unwrap();
        let bytes = encode(&spec, &components(&spec, &formats));
        let request = GeneralPart1Request::default();
        let expected = decode_on_threads(&bytes, request, 1, false)
            .result
            .unwrap()
            .unwrap();
        let layout = output_layout(&bytes, request);
        let (width, height, bits, signed) = description(&expected);
        let planes = padded_shapes(&layout, false);
        let mut cases: Vec<(&str, (u32, u32, u8, bool), Vec<PlaneShape>, bool)> = vec![
            (
                "width",
                (width + 1, height, bits, signed),
                planes.clone(),
                false,
            ),
            (
                "height",
                (width, height - 1, bits, signed),
                planes.clone(),
                false,
            ),
            (
                "precision",
                (width, height, bits + 1, signed),
                planes.clone(),
                false,
            ),
            (
                "signedness",
                (width, height, bits, !signed),
                planes.clone(),
                false,
            ),
            (
                "plane count",
                (width, height, bits, signed),
                planes[..2].to_vec(),
                false,
            ),
            // Subsampled components of different sizes cannot interleave.
            (
                "interleaved",
                (width, height, bits, signed),
                padded_shapes(&layout, true),
                true,
            ),
        ];
        for plane in 0..planes.len() {
            let (plane_width, plane_height, stride, len) = planes[plane];
            let unit = layout[plane].2;
            for (what, shape) in [
                ("plane width", (plane_width - 1, plane_height, stride, len)),
                (
                    "plane height",
                    (plane_width, plane_height + 1, stride, len + stride),
                ),
                (
                    "short",
                    (plane_width, plane_height, stride, len - ROW_PADDING - 1),
                ),
                (
                    "stride",
                    (
                        plane_width,
                        plane_height,
                        plane_width as usize * unit - 1,
                        len,
                    ),
                ),
            ] {
                let mut shapes = planes.clone();
                shapes[plane] = shape;
                cases.push((what, (width, height, bits, signed), shapes, false));
            }
        }
        for (what, description, shapes, interleaved) in cases {
            DECODED_CODE_BLOCKS.with(|blocks| blocks.set(0));
            let (result, buffers) = write_into(
                &bytes,
                request,
                GeneralPart1Control::default(),
                description,
                &shapes,
                interleaved,
            );
            assert_eq!(result, Ok(GeneralPart1Written::Mismatched), "{what}");
            assert_eq!(DECODED_CODE_BLOCKS.with(core::cell::Cell::get), 0, "{what}");
            assert!(
                buffers.iter().flatten().all(|byte| *byte == SENTINEL),
                "{what}"
            );
        }
        // The exact target with its final padding left off still holds
        // every row.
        let mut shapes = planes;
        for shape in &mut shapes {
            shape.3 -= ROW_PADDING;
        }
        let (result, buffers) = write_into(
            &bytes,
            request,
            GeneralPart1Control::default(),
            description(&expected),
            &shapes,
            false,
        );
        assert!(matches!(result, Ok(GeneralPart1Written::Written(_))));
        let mut padded = buffers.clone();
        for buffer in &mut padded {
            buffer.extend_from_slice(&[SENTINEL; ROW_PADDING]);
        }
        let padded_shapes = shapes
            .iter()
            .map(|(width, height, stride, len)| (*width, *height, *stride, len + ROW_PADDING))
            .collect::<Vec<_>>();
        assert_rows(
            &padded,
            &padded_shapes,
            &layout,
            &expected,
            false,
            "unpadded end",
        );
    }

    /// A decode into caller-owned rows that stops or fails writes nothing:
    /// a set stop flag reports the stop, and damaged tile data gives the
    /// owned decode's error at every thread count, or its samples where the
    /// owned decode succeeds.
    #[test]
    fn stopped_and_failed_direct_writes_leave_the_target_unchanged() {
        let mut failures = 0;
        for style in [0, HT] {
            for (spec, formats) in [
                threading_specs(false, style).swap_remove(2),
                threading_specs(true, style).swap_remove(0),
            ] {
                let bytes = encode(&spec, &components(&spec, &formats));
                let request = GeneralPart1Request::default();
                let expected = decode_on_threads(&bytes, request, 1, false)
                    .result
                    .unwrap()
                    .unwrap();
                let layout = output_layout(&bytes, request);
                let shapes = padded_shapes(&layout, false);
                let stop = AtomicBool::new(true);
                for threads in [1, 3] {
                    let control = GeneralPart1Control {
                        stop: Some(&stop),
                        ..GeneralPart1Control::default().with_threads(threads)
                    };
                    let (result, buffers) = write_into(
                        &bytes,
                        request,
                        control,
                        description(&expected),
                        &shapes,
                        false,
                    );
                    assert_eq!(result, Ok(GeneralPart1Written::Stopped));
                    assert!(buffers.iter().flatten().all(|byte| *byte == SENTINEL));
                }
                let start = bytes
                    .windows(2)
                    .position(|marker| marker == [0xff, 0x93])
                    .unwrap()
                    + 2;
                for position in (start..bytes.len() - 2).step_by(37) {
                    let mut damaged = bytes.clone();
                    damaged[position] ^= 0x5a;
                    // Damage to a later tile-part header refuses admission.
                    let admitted = parse(&damaged).is_ok_and(|parsed| {
                        plan_general_part1_codestream(&damaged, &parsed).is_ok()
                    });
                    if !admitted {
                        continue;
                    }
                    let serial = decode_on_threads(&damaged, request, 1, false).result;
                    for threads in [1, 3, 8] {
                        let context = alloc::format!("byte {position}, {threads} threads");
                        let control = GeneralPart1Control::default().with_threads(threads);
                        let (result, buffers) = write_into(
                            &damaged,
                            request,
                            control,
                            description(&expected),
                            &shapes,
                            false,
                        );
                        match &serial {
                            Err(error) => {
                                assert_eq!(result.as_ref().err(), Some(error), "{context}");
                                assert!(
                                    buffers.iter().flatten().all(|byte| *byte == SENTINEL),
                                    "{context}"
                                );
                                failures += 1;
                            }
                            Ok(Some(image)) => {
                                assert!(
                                    matches!(result, Ok(GeneralPart1Written::Written(_))),
                                    "{context}"
                                );
                                assert_rows(&buffers, &shapes, &layout, image, false, &context);
                            }
                            Ok(None) => unreachable!(),
                        }
                    }
                }
            }
        }
        assert!(failures > 0);
    }

    /// A decode that shares its work among threads fails exactly as the
    /// serial decode fails: damaged tile data anywhere gives the serial
    /// decode's error, or its output, at every thread count.
    #[test]
    fn threaded_decodes_fail_as_serial_decodes_fail() {
        let mut failures = 0;
        for style in [0, HT] {
            for irreversible in [false, true] {
                let (spec, formats) = threading_specs(irreversible, style).swap_remove(0);
                let bytes = encode(&spec, &components(&spec, &formats));
                let start = bytes
                    .windows(2)
                    .position(|marker| marker == [0xff, 0x93])
                    .unwrap()
                    + 2;
                for position in (start..bytes.len() - 2).step_by(13) {
                    let mut damaged = bytes.clone();
                    damaged[position] ^= 0x5a;
                    let request = GeneralPart1Request::default();
                    let serial = decode_on_threads(&damaged, request, 1, false).result;
                    failures += usize::from(serial.is_err());
                    for threads in [2, 3, 8] {
                        let threaded = decode_on_threads(&damaged, request, threads, true).result;
                        assert_eq!(
                            threaded, serial,
                            "byte {position}, {threads} threads, {spec:?}"
                        );
                    }
                }
            }
        }
        assert!(failures > 0);
    }

    /// Threads the operating system refuses to a tile's shared work lower
    /// the parallelism without failing or changing the output, and the
    /// first refusal ends the requests.
    #[test]
    fn refused_threads_for_shared_work_lower_parallelism_without_failing() {
        for irreversible in [false, true] {
            let (spec, formats) = threading_specs(irreversible, 0).swap_remove(0);
            let bytes = encode(&spec, &components(&spec, &formats));
            let request = GeneralPart1Request::default();
            let serial = decode_on_threads(&bytes, request, 1, false).result.unwrap();
            for granted in [0, 1, 2] {
                threads::GRANTED_THREADS.with(|threads| threads.set(granted));
                let threaded = decode_on_threads(&bytes, request, 4, true);
                threads::GRANTED_THREADS.with(|threads| threads.set(usize::MAX));
                let refused = threads::REFUSED_THREADS.with(core::cell::Cell::get);
                assert_eq!(refused, 1, "{granted} granted");
                assert!(threaded.peak <= granted + 1, "{granted} granted");
                assert_eq!(threaded.result.unwrap(), serial, "{granted} granted");
            }
        }
    }

    /// SPcod/SPcoc bit 6: HT code-blocks (ISO/IEC 15444-15 Table A.3).
    const HT: u8 = 0x40;

    /// `spec` with every coding specification it uses given `style`.
    fn with_style(spec: &SyntheticSpec, style: u8) -> SyntheticSpec {
        let mut spec = spec.clone();
        spec.code_block_style = style;
        for (_, coding) in &mut spec.component_coding {
            coding.code_block_style = style;
        }
        for tile in &mut spec.tile_overrides {
            tile.coding.code_block_style = style;
            for (_, coding) in &mut tile.component_coding {
                coding.code_block_style = style;
            }
        }
        spec
    }

    /// Encode `spec` once with HT code-blocks in `style` and once with
    /// classic code-blocks over the same coefficients. The HT decode must
    /// match the input as [`assert_round_trip`] requires and equal the
    /// classic decode exactly, for both transforms, since both code every
    /// magnitude bit.
    fn assert_ht_round_trip(spec: &SyntheticSpec, formats: &[(u8, bool)], style: u8) -> Vec<u8> {
        let ht = with_style(spec, style);
        let bytes = assert_round_trip(&ht, formats);
        let codestream = parse(&bytes).unwrap();
        assert_eq!(codestream.kind, CodestreamKind::Htj2k);
        assert!(is_general_part1_codestream(&bytes, &codestream), "{ht:?}");
        let classic = encode(&with_style(spec, style & !HT), &components(spec, formats));
        assert_eq!(
            decode_general_part1(&bytes, None, None).unwrap(),
            decode_general_part1(&classic, None, None).unwrap(),
            "{ht:?}"
        );
        bytes
    }

    #[test]
    fn ht_code_blocks_round_trip_in_every_progression_order() {
        for style in [HT, HT | VCAUSAL] {
            for progression in ORDERS {
                for explicit in [false, true] {
                    let mut spec = base();
                    spec.progression = progression;
                    if explicit {
                        explicit_precincts(&mut spec);
                    }
                    assert_ht_round_trip(&spec, &[(8, false), (12, true)], style);
                    assert_ht_round_trip(&lossy(spec), &[(8, false)], style);
                }
            }
        }
    }

    #[test]
    fn ht_code_blocks_round_trip_with_the_general_constructs() {
        // Component transforms, with per-component coding.
        let mut spec = base();
        spec.component_transform = true;
        spec.component_coding = vec![(3, component_coding(1, false))];
        assert_ht_round_trip(&spec, &[(8, false); 4], HT);
        let mut spec = lossy(base());
        spec.component_transform = true;
        assert_ht_round_trip(&spec, &[(8, false); 3], HT | VCAUSAL);

        // Maxshift regions of interest for both transforms.
        let mut spec = base();
        spec.rois = vec![roi(None, 0, 12), roi(None, 1, 13)];
        assert_ht_round_trip(&spec, &[(8, false), (8, true)], HT);
        let mut spec = lossy(base());
        spec.rois = vec![roi(None, 1, 15)];
        assert_ht_round_trip(&spec, &[(8, false), (8, false)], HT);

        // Subsampling with odd image and tile origins.
        let mut spec = base();
        spec.image_origin = (5, 3);
        spec.tile_origin = (1, 2);
        spec.sampling = vec![(1, 1), (2, 3), (3, 1)];
        assert_ht_round_trip(&spec, &[(8, false), (9, true), (12, false)], HT);

        // Tile grids, interleaved tile-parts, PPT, SOP and EPH, tile-header
        // coding and Maxshift overrides.
        let mut spec = tiled(base(), (20, 16));
        spec.image_origin = (3, 1);
        spec.tile_parts = 2;
        spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        spec.packet_headers = SyntheticPacketHeaders::Ppt;
        spec.sop = true;
        spec.eph = true;
        let mut coding = override_coding(1);
        coding.irreversible = true;
        coding.quantisation = SyntheticQuantisation::Derived;
        let mut transform = SyntheticTileOverride::new(2, coding);
        transform.cod = true;
        transform.qcd = true;
        spec.tile_overrides = vec![transform];
        spec.rois = vec![roi(None, 0, 12), roi(Some(1), 1, 11)];
        assert_ht_round_trip(&spec, &[(8, false), (9, true)], HT);

        // PPM, with packet length markers.
        let mut spec = tiled(base(), (16, 16));
        spec.packet_headers = SyntheticPacketHeaders::Ppm;
        spec.tlm = true;
        spec.packet_lengths = SyntheticPacketLengths::Plm;
        assert_ht_round_trip(&spec, &[(8, false), (16, true)], HT);
    }

    #[test]
    fn ht_code_blocks_fill_the_thirty_plane_store() {
        let mut spec = SyntheticSpec::new(19, 13);
        spec.decomposition_levels = 0;
        spec.layers = 2;
        spec.code_block_style = HT;
        for signed in [false, true] {
            let originals = wide_components(&spec, &[(32, signed, 31)]);
            let bytes = assert_wide_round_trip(&spec, &originals, 0);
            assert_eq!(parse(&bytes).unwrap().kind, CodestreamKind::Htj2k);
        }
    }

    #[test]
    fn ht_layers_resolutions_and_components_select_like_classic_code_blocks() {
        let mut spec = base();
        spec.layers = 4;
        let formats = [(8, false), (10, true), (8, false)];
        let originals = components(&spec, &formats);
        let ht = encode(&with_style(&spec, HT), &originals);
        let classic = encode(&spec, &originals);
        // Each HT code-block arrives whole in one layer, so a layer limit
        // leaves the later code-blocks at zero rather than refining them.
        for layers in 1..=4 {
            let decoded = decode_general_part1(&ht, None, Some(layers)).unwrap();
            assert_eq!(decoded.components.len(), 3);
        }
        for selection in [&[2_u16][..], &[1, 0]] {
            assert_eq!(
                decode_general_part1(&ht, Some(selection), None).unwrap(),
                decode_general_part1(&classic, Some(selection), None).unwrap()
            );
        }
    }

    /// Replace the Ccap^15 word of a synthetic HTJ2K codestream.
    fn with_ccap15(bytes: &[u8], ccap: u16) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        let cap = first_marker(&bytes, 0xff50);
        bytes[cap + 8..cap + 10].copy_from_slice(&ccap.to_be_bytes());
        bytes
    }

    /// SPcod/SPcoc bits 6 and 7: mixed code-blocks (ISO/IEC 15444-15
    /// Table A.4).
    const MIXED: u8 = 0xc0;
    /// Ccap^15 bits 15 and 14 (ISO/IEC 15444-15 clause A.3.2).
    const HTDECLARED: u16 = 0x8000;
    const MIXED_POPULATION: u16 = 0xc000;

    /// `spec` with mixed code-block styles under the MIXED population, and
    /// every other code-block classic.
    fn mixed(spec: &SyntheticSpec, style: u8) -> SyntheticSpec {
        let mut spec = with_style(spec, MIXED | style);
        spec.part15_population = MIXED_POPULATION;
        spec.mixed_classic_blocks = true;
        spec
    }

    #[test]
    fn the_native_cleanup_kernel_decodes_ht_sets_on_the_general_path() {
        NATIVE_HT_CLEANUPS.with(|sets| sets.set(0));
        DECODED_HT_CODE_BLOCKS.with(|blocks| blocks.set(0));
        assert_ht_round_trip(&base(), &[(8, false), (12, true)], HT);
        let native = NATIVE_HT_CLEANUPS.with(core::cell::Cell::get);
        let decoded = DECODED_HT_CODE_BLOCKS.with(core::cell::Cell::get);
        assert!(native > 0 && native <= decoded, "{native} of {decoded}");
    }

    /// The HT and the classic code-blocks one decode reads.
    fn decoded_kinds(bytes: &[u8], max_layers: Option<u16>) -> Result<(usize, usize)> {
        DECODED_CODE_BLOCKS.with(|blocks| blocks.set(0));
        DECODED_HT_CODE_BLOCKS.with(|blocks| blocks.set(0));
        let result = decode_general_part1(bytes, None, max_layers);
        let all = DECODED_CODE_BLOCKS.with(core::cell::Cell::get);
        let ht = DECODED_HT_CODE_BLOCKS.with(core::cell::Cell::get);
        result.map(|_| (ht, all - ht))
    }

    fn mixed_placeholders() -> (usize, usize) {
        MIXED_PLACEHOLDERS.with(|events| events.replace((0, 0)))
    }

    #[test]
    fn mixed_code_blocks_round_trip_in_every_progression_order() {
        for style in [0, VCAUSAL] {
            for progression in ORDERS {
                for explicit in [false, true] {
                    let mut spec = base();
                    spec.layers = 4;
                    spec.progression = progression;
                    if explicit {
                        explicit_precincts(&mut spec);
                    }
                    let spec = mixed(&spec, style);
                    mixed_placeholders();
                    let bytes = assert_round_trip(&spec, &[(8, false), (12, true)]);
                    let codestream = parse(&bytes).unwrap();
                    assert_eq!(
                        codestream
                            .capability
                            .as_ref()
                            .unwrap()
                            .part15
                            .unwrap()
                            .code_block_mode,
                        Part15CodeBlockMode::Mixed
                    );
                    assert!(is_general_part1_codestream(&bytes, &codestream));
                    let (ht, classic) = decoded_kinds(&bytes, None).unwrap();
                    assert!(ht > 0 && classic > 0, "{ht} HT, {classic} classic");
                    // HT code-blocks after a zero-length placeholder set.
                    assert!(mixed_placeholders().0 > 0);
                    assert_round_trip(&lossy(spec), &[(8, false)]);
                }
            }
        }
    }

    #[test]
    fn mixed_code_blocks_round_trip_with_the_general_constructs() {
        // Per-component coding, regions of interest and component
        // transforms.
        let mut spec = base();
        spec.layers = 4;
        spec.component_transform = true;
        spec.component_coding = vec![(3, component_coding(1, false))];
        spec.rois = vec![roi(None, 0, 12)];
        assert_round_trip(&mixed(&spec, 0), &[(8, false); 4]);
        let mut spec = lossy(base());
        spec.layers = 4;
        spec.component_transform = true;
        assert_round_trip(&mixed(&spec, VCAUSAL), &[(8, false); 3]);

        // Tile grids with tile-parts, PPT, SOP and EPH and a tile-header
        // COD.
        let mut spec = tiled(base(), (20, 16));
        spec.layers = 4;
        spec.tile_parts = 2;
        spec.tile_part_order = SyntheticTilePartOrder::Interleaved;
        spec.packet_headers = SyntheticPacketHeaders::Ppt;
        spec.sop = true;
        spec.eph = true;
        let mut transform = SyntheticTileOverride::new(2, override_coding(1));
        transform.cod = true;
        spec.tile_overrides = vec![transform];
        assert_round_trip(&mixed(&spec, 0), &[(8, false), (9, true)]);

        // A single layer, where each code-block has one contribution.
        let mut spec = base();
        spec.layers = 1;
        let bytes = assert_round_trip(&mixed(&spec, 0), &[(8, false), (8, true)]);
        let (ht, classic) = decoded_kinds(&bytes, None).unwrap();
        assert!(ht > 0 && classic > 0, "{ht} HT, {classic} classic");
    }

    #[test]
    fn mixed_styles_under_htonly_code_every_block_ht() {
        // With HTONLY every code-block is HT, so no length field needs the
        // clause A.4 signature (ISO/IEC 15444-15 clause A.3.2, PDF page 36).
        let mut spec = base();
        spec.layers = 4;
        let formats = [(8, false), (10, true)];
        let originals = components(&spec, &formats);
        let ht = encode(&with_style(&spec, HT), &originals);
        let mixed_style = assert_round_trip(&with_style(&spec, MIXED), &formats);
        assert_eq!(
            parse(&mixed_style)
                .unwrap()
                .capability
                .unwrap()
                .part15
                .unwrap()
                .code_block_mode,
            Part15CodeBlockMode::HtOnly
        );
        assert_eq!(
            decode_general_part1(&mixed_style, None, None).unwrap(),
            decode_general_part1(&ht, None, None).unwrap()
        );
        let (_, classic) = decoded_kinds(&mixed_style, None).unwrap();
        assert_eq!(classic, 0);
    }

    #[test]
    fn htdeclared_and_mixed_populations_admit_classic_and_ht_tile_components() {
        let mut ht_component = component_coding(2, false);
        ht_component.code_block_style = HT;
        let mut mixed_component = component_coding(3, true);
        mixed_component.code_block_style = MIXED;
        mixed_component.quantisation = SyntheticQuantisation::Derived;
        for (population, coding) in [
            (HTDECLARED, vec![(1, ht_component.clone())]),
            (
                MIXED_POPULATION,
                vec![(1, ht_component.clone()), (2, mixed_component.clone())],
            ),
        ] {
            let mut spec = base();
            spec.layers = 4;
            spec.part15_population = population;
            spec.mixed_classic_blocks = true;
            spec.component_coding = coding;
            let bytes = assert_round_trip(&spec, &[(8, false), (10, true), (8, false)]);
            assert_eq!(parse(&bytes).unwrap().kind, CodestreamKind::Htj2k);
            let (ht, classic) = decoded_kinds(&bytes, None).unwrap();
            assert!(ht > 0 && classic > 0, "{ht} HT, {classic} classic");
        }
    }

    #[test]
    fn mixed_code_blocks_resolve_their_placeholders_under_layer_limits() {
        let mut spec = base();
        spec.layers = 4;
        let spec = mixed(&spec, 0);
        let bytes = encode(&spec, &components(&spec, &[(8, false), (10, true)]));
        mixed_placeholders();
        let (mut dropped, mut filled) = (0, 0);
        for layers in 1..4 {
            EMPTY_SEGMENT_CODE_BLOCKS.with(|blocks| blocks.set(0));
            decoded_kinds(&bytes, Some(layers))
                .unwrap_or_else(|error| panic!("{layers} layers: {error}"));
            // A classic code-block whose retained passes carry no bytes
            // decodes through the end-of-data fill, as for Part 1.
            filled += EMPTY_SEGMENT_CODE_BLOCKS.with(core::cell::Cell::get);
            dropped += mixed_placeholders().1;
        }
        // An HT code-block whose retained contributions are placeholders
        // only decodes to zero.
        assert!(dropped > 0);
        assert!(filled > 0);
        assert!(decoded_kinds(&bytes, None).is_ok());
        assert_eq!(mixed_placeholders().1, 0);
    }

    #[test]
    fn mixed_signalling_outside_part15_is_refused() {
        let spec = with_style(&base(), HT);
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        let cod = first_marker(&bytes, 0xff52);

        // HTDECLARED with a mixed style, HTONLY with a classic style and
        // mixed styles with reserved bits contradict Part 15 (clauses A.3.2
        // and A.4, PDF pages 36–38), as does bit 7 without bit 6, which is
        // reserved in Part 1 (ISO/IEC 15444-1 Table A.19, PDF page 49).
        for (ccap, style) in [
            (HTDECLARED, MIXED),
            (0, 0),
            (0, MIXED | 0x01),
            (0, MIXED | 0x04),
            (0, 0x80),
            (HTDECLARED, 0x80),
            (MIXED_POPULATION, 0x80),
            (MIXED_POPULATION, 0x88),
        ] {
            let mut declared = with_ccap15(&bytes, ccap | 19);
            declared[cod + 12] = style;
            assert!(
                matches!(
                    decode_general_part1(&declared, None, None),
                    Err(CodestreamError::InvalidMarker { .. })
                ),
                "{ccap:#x} {style:#x}"
            );
        }

        // The same contradictions in a tile-header COD.
        let mut spec = tiled(mixed(&base(), 0), (20, 16));
        let mut transform = SyntheticTileOverride::new(1, mixed(&override_coding(1), 0));
        transform.cod = true;
        spec.tile_overrides = vec![transform];
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let tile_cod = bytes
            .windows(2)
            .enumerate()
            .filter(|(_, window)| window == &[0xff, 0x52])
            .nth(1)
            .unwrap()
            .0;
        for style in [MIXED | 0x01, MIXED | 0x04] {
            let mut reserved = bytes.clone();
            reserved[tile_cod + 12] = style;
            assert!(matches!(
                decode_general_part1(&reserved, None, None),
                Err(CodestreamError::InvalidMarker { .. })
            ));
        }
        // Ccap^15 bit 11: tile headers carry coding parameters.
        let main_cod = first_marker(&bytes, 0xff52);
        let mut declared = with_ccap15(&bytes, HTDECLARED | 0x0800 | 19);
        declared[main_cod + 12] = 0;
        assert!(matches!(
            decode_general_part1(&declared, None, None),
            Err(CodestreamError::InvalidMarker {
                marker: Some(Marker::Cap),
                ..
            })
        ));

        // A CAP declaring a capability beyond Part 15.
        let cap = first_marker(&bytes, 0xff50);
        let length = usize::from(u16::from_be_bytes([bytes[cap + 2], bytes[cap + 3]]));
        let mut segment = vec![0xff, 0x50, 0x00, 0x0a];
        segment.extend_from_slice(&((1_u32 << (32 - 15)) | (1 << (32 - 2))).to_be_bytes());
        segment.extend_from_slice(&0_u16.to_be_bytes());
        segment.extend_from_slice(&bytes[cap + 8..cap + 10]);
        let length_with_part2 = segment.len() - 2;
        segment[2..4].copy_from_slice(&(length_with_part2 as u16).to_be_bytes());
        let part2 = [&bytes[..cap], &segment[..], &bytes[cap + 2 + length..]].concat();
        assert!(!is_general_part1_profile(&parse(&part2).unwrap()));
        assert!(matches!(
            decode_general_part1(&part2, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::MarkerSegment,
                marker: Some(Marker::Cap),
                ..
            })
        ));

        // Classic codestreams with HT code-block styles remain refused.
        let classic = encode(&base(), &components(&base(), &[(8, false)]));
        let mut styled = classic.clone();
        let cod = first_marker(&styled, 0xff52);
        styled[cod + 12] = HT;
        assert!(matches!(
            decode_general_part1(&styled, None, None),
            Err(CodestreamError::Unsupported {
                construct: UnsupportedConstruct::Tier1Decode,
                marker: Some(Marker::Cod),
                ..
            })
        ));
    }

    #[test]
    fn ht_sets_below_the_least_significant_bit_plane_fall_back() {
        // A lossless Cleanup-only 4 by 4 code-block of a sub-band with five
        // magnitude bit-planes: its Cleanup pass lies at the least
        // significant bit-plane.
        let coefficients = (0..16).map(|i| (i * 7 % 31) - 15).collect::<Vec<i32>>();
        let block = emuella_j2k_ht::encode_ht_cleanup_block(&coefficients, 4, 4, 4, 5)
            .unwrap()
            .unwrap();
        let missing = block.missing_most_significant_bitplanes;
        assert_eq!(missing, 4);
        let cleanup = block.segment;
        let spec = with_style(&base(), HT);
        let bytes = encode(&spec, &components(&spec, &[(8, false)]));
        let coding_style = parse(&bytes).unwrap().effective_coding_style(0).unwrap();
        let set = |byte_offset, byte_len, coding_passes, skipped| HtCodeBlockCodingSet {
            byte_offset,
            byte_len,
            cleanup_byte_len: cleanup.len(),
            coding_passes,
            missing_most_significant_bitplanes: skipped,
        };
        let decode = |payload: &[u8], sets: Vec<HtCodeBlockCodingSet>| {
            let contribution = PacketCodeBlockContribution {
                component_index: 0,
                resolution: 0,
                subband: PacketSubbandKind::LowLow,
                subband_index: 0,
                code_block_x: 0,
                code_block_y: 0,
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                available_bitplanes: 5,
                irreversible_quantization_step: None,
                missing_most_significant_bitplanes: missing,
                coding_passes: sets.iter().map(|set| set.coding_passes).sum(),
                codeword_len: payload.len(),
                payload_offset: 0,
                segment_ranges: Vec::new(),
                coding_segments: Vec::new(),
                ht_coded: true,
                expanded_ht_coding_sets: Some(sets.into_boxed_slice()),
            };
            let mut workspace = Part1ComponentDecodeWorkspace::default();
            decode_code_block(
                &ContiguousPacketSource { bytes: payload },
                coding_style,
                &contribution,
                false,
                &mut workspace,
            )
            .map(|()| workspace.coefficient_scratch.clone())
        };
        let len = cleanup.len();
        assert_eq!(
            decode(&cleanup, vec![set(0, len, 1, missing)]).unwrap(),
            coefficients
        );
        // SigProp and MagRef passes below the least significant bit-plane
        // are not decoded.
        let refined = [&cleanup[..], &[0x12, 0x34]].concat();
        assert_eq!(
            decode(&refined, vec![set(0, len + 2, 3, missing)]).unwrap(),
            coefficients
        );
        // Skipped refinement bytes still meet ISO/IEC 15444-15 7.1.1.
        for damaged in [&[0x12_u8, 0xff][..], &[0xff, 0x90], &[0; 2047]] {
            let refined = [&cleanup[..], damaged].concat();
            assert!(matches!(
                decode(&refined, vec![set(0, refined.len(), 3, missing)]),
                Err(CodestreamError::InvalidMarker { .. })
            ));
        }
        // A later set below the least significant bit-plane yields to the
        // earlier set.
        let repeated = [&cleanup[..], &cleanup[..]].concat();
        assert_eq!(
            decode(
                &repeated,
                vec![set(0, len, 1, missing), set(len, len, 1, missing + 1)]
            )
            .unwrap(),
            coefficients
        );
        // With no set above it the code-block is refused.
        assert!(matches!(
            decode(&cleanup, vec![set(0, len, 1, missing + 1)]),
            Err(CodestreamError::InvalidMarker { .. })
        ));
    }

    #[test]
    fn ht_magnitude_bit_planes_beyond_the_store_are_refused_at_admission() {
        let spec = with_style(&base(), HT);
        let bytes = encode(&spec, &components(&spec, &[(16, false)]));
        let qcd = first_marker(&bytes, 0xff5c);
        let guard = bytes[qcd + 4] >> 5;
        let mut beyond = bytes.clone();
        beyond[qcd + 5] = (32 - guard) << 3;
        let codestream = parse(&beyond).unwrap();
        assert!(!is_general_part1_codestream(&beyond, &codestream));
        assert!(matches!(
            admit_general_part1_codestream(&beyond, &codestream),
            Err(CodestreamError::Unsupported {
                marker: Some(Marker::Qcd),
                ..
            })
        ));
    }

    #[test]
    fn damaged_ht_code_blocks_fail_closed() {
        let mut spec = with_style(&base(), HT);
        spec.sop = true;
        spec.eph = true;
        let bytes = encode(&spec, &components(&spec, &[(8, false), (8, false)]));
        let sod = first_marker(&bytes, 0xff93) + 2;
        for cut in [sod + 1, sod + 7, bytes.len() / 2, bytes.len() - 3] {
            let mut truncated = bytes[..cut].to_vec();
            truncated.extend_from_slice(&[0xff, 0xd9]);
            assert!(decode_general_part1(&truncated, None, None).is_err());
        }
        // Flipping body bytes must either fail or decode; never panic.
        let mut failures = 0;
        for offset in (sod..bytes.len() - 2).step_by(3) {
            let mut damaged = bytes.clone();
            damaged[offset] ^= 0x5a;
            failures += usize::from(decode_general_part1(&damaged, None, None).is_err());
        }
        assert!(failures > 0);
    }

    /// The synthetic P0.06 parity fixture of the core crate's route tests:
    /// Rsiz 2, one 513 by 129 tile, four unsigned 12-bit components sampled
    /// 1x1/2x1/1x2/2x2, four-layer RPCL six-level 9-7 with 64 by 64
    /// code-blocks, a 5-3 COC for component three, QCC for components one to
    /// three, and component-zero Maxshift 11 in the main header overridden
    /// by 9 in tile zero, its twelve encoded tile-parts joined into one.
    fn p0_06_parity_fixture() -> Vec<u8> {
        let mut spec = SyntheticSpec::new(513, 129);
        spec.sampling = vec![(1, 1), (2, 1), (1, 2), (2, 2)];
        spec.irreversible = true;
        spec.decomposition_levels = 6;
        spec.code_block_exponents = (6, 6);
        spec.progression = ProgressionOrder::Rpcl;
        spec.layers = 4;
        let mut reversible = spec.clone();
        reversible.irreversible = false;
        spec.component_coding = vec![(1, spec.clone()), (2, spec.clone()), (3, reversible)];
        spec.rois = vec![roi(None, 0, 11), roi(Some(0), 0, 9)];
        spec.tile_parts = 12;
        let planes = (0..4)
            .map(|index| {
                let (width, height) = spec.component_dimensions(index);
                synthetic_component_around_centre(12, false, 5, width, height, 13 + index as u32)
            })
            .collect::<Vec<_>>();
        let encoded = encode(&spec, &planes);
        // Main header: keep every segment but the COC of components one and
        // two, and signal Rsiz 2.
        let mut output = vec![0xff, 0x4f];
        let mut offset = 2;
        while encoded[offset..offset + 2] != [0xff, 0x90] {
            let length = usize::from(u16::from_be_bytes([
                encoded[offset + 2],
                encoded[offset + 3],
            ]));
            let segment = &encoded[offset..offset + 2 + length];
            if segment[..2] == [0xff, 0x51] {
                output.extend_from_slice(&segment[..4]);
                output.extend_from_slice(&2_u16.to_be_bytes());
                output.extend_from_slice(&segment[6..]);
            } else if !(segment[..2] == [0xff, 0x53] && matches!(segment[4], 1 | 2)) {
                output.extend_from_slice(segment);
            }
            offset += 2 + length;
        }
        // Tile-parts: the first one's header with every body joined.
        let mut header = None;
        let mut body = Vec::new();
        while encoded[offset..offset + 2] == [0xff, 0x90] {
            let psot = u32::from_be_bytes(encoded[offset + 6..offset + 10].try_into().unwrap());
            let part = &encoded[offset..offset + psot as usize];
            let sod = (12..part.len() - 1)
                .find(|&index| part[index..index + 2] == [0xff, 0x93])
                .unwrap();
            header.get_or_insert_with(|| part[12..sod].to_vec());
            body.extend_from_slice(&part[sod + 2..]);
            offset += psot as usize;
        }
        let header = header.unwrap();
        let psot = u32::try_from(14 + header.len() + body.len()).unwrap();
        output.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0]);
        output.extend_from_slice(&psot.to_be_bytes());
        output.extend_from_slice(&[0, 1]);
        output.extend_from_slice(&header);
        output.extend_from_slice(&[0xff, 0x93]);
        output.extend_from_slice(&body);
        output.extend_from_slice(&[0xff, 0xd9]);
        output
    }

    /// SHA-256 of the P0.06 parity fixture's bytes, which the core crate's
    /// route tests also pin, so both crates decode the same codestream.
    const P0_06_PARITY_FIXTURE: &str =
        "dfe4c0b5e7a38d0a641a129c2dd60d6a6aabd494b929c96a1bd178aa1f14bc20";
    /// SHA-256 of the component-zero samples at reduction three that the
    /// retired `part1-reduced-roi-irreversible` route returned for that
    /// fixture, recorded before its deletion.
    const P0_06_RETIRED_ROUTE_SAMPLES: &str =
        "7927e30a4b2c5f9e3b85fe533143016f1eb185d5aa926e2e3e8876c95fd8980a";

    /// The general path reconstructs a realigned region-of-interest
    /// coefficient (H.1 steps 3 and 4, PDF page 156) with r = 1/2 in
    /// equation E-6, a parameter the decoder chooses (E.1.1.2, PDF page 130;
    /// ISO/IEC 15444-1:2024, retrieval
    /// 34e5d1639b9f121807e620c001893ca9d2c8f977). The general path with only
    /// that choice changed to r = 0 reproduces the retired route's samples
    /// exactly, so on this fixture the two paths differ only in the
    /// reconstruction parameter: in 154 of the 1105 samples, by one.
    #[test]
    fn p0_06_outputs_differ_only_in_the_reconstruction_parameter() {
        let digest = |bytes: &[u8]| {
            use core::fmt::Write;
            use sha2::{Digest, Sha256};
            Sha256::digest(bytes)
                .iter()
                .fold(String::new(), |mut encoded, byte| {
                    write!(encoded, "{byte:02x}").unwrap();
                    encoded
                })
        };
        let component_zero_at_reduction_three = || GeneralPart1Request {
            components: Some(&[0]),
            discard_levels: 3,
            ..GeneralPart1Request::default()
        };
        let input = p0_06_parity_fixture();
        assert_eq!(digest(&input), P0_06_PARITY_FIXTURE);
        let general = decode_request(&input, component_zero_at_reduction_three()).unwrap();
        ROI_RECONSTRUCTION_AT_ZERO.set(true);
        let at_zero = decode_request(&input, component_zero_at_reduction_three());
        ROI_RECONSTRUCTION_AT_ZERO.set(false);
        let at_zero = at_zero.unwrap();
        assert_eq!(
            (general.width, general.height, general.bits_per_sample),
            (65, 17, 12)
        );
        let (general, at_zero) = (
            &general.components[0].samples,
            &at_zero.components[0].samples,
        );
        assert_eq!(digest(at_zero), P0_06_RETIRED_ROUTE_SAMPLES);
        let differences: Vec<i32> = general
            .as_chunks::<2>()
            .0
            .iter()
            .zip(at_zero.as_chunks::<2>().0)
            .map(|(general, at_zero)| {
                i32::from(u16::from_le_bytes(*general)) - i32::from(u16::from_le_bytes(*at_zero))
            })
            .filter(|&difference| difference != 0)
            .collect();
        assert_eq!(general.len(), 2 * 1105);
        assert_eq!(
            (
                differences.len(),
                differences.iter().map(|difference| difference.abs()).max()
            ),
            (154, Some(1))
        );
    }
}
