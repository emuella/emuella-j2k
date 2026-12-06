# General Part 1 decode path

The profile-scoped decoders admit codestreams that match a fixed, calibrated
shape. The general Part 1 path decodes any classic Part 1 codestream inside a
construct-based admission envelope, deriving each behaviour from the
standard rather than from a profile. This document is its design record. The
public contract for each admitted request lives in the
[decoder profile contracts](decoding-profiles.md#general-part1-component-decode).

## Place in the decode route

`decode` tries the existing routes first, in their established order. The
general path runs only when every one of them has declined the input, so
existing routes, their admission and their outputs do not change. It is
reached for raw J2K codestreams in `DecodeMode::Components`; rendered
projection and JP2-wrapped codestreams of general-only inputs stay
unsupported until a presentation policy for them is chosen; native component
samples remain the compatibility anchor. Partial decode, its work plans and its
target information refuse inputs admitted only by this path, so the
full-decode-then-crop compatibility route is not widened. `decode_shape` and
inspection support status use the same admission predicate, so a shape or a
`Supported` status is only reported for a request the path can decode.

## Admission

Admission is a function of the main and tile-part headers. It does not
read packet data; damaged or truncated packet data still fails during decode
with a typed error. `admit_general_part1_codestream` and
`is_general_part1_codestream` take the codestream bytes as well as the parsed
markers, resolve the effective COD, COC, QCD, QCC and POC of every tile
(A.6, PDF pages 43–56), and check each tile's coding style and quantisation.
Decode, `decode_shape` and inspection use them. The older header-only
`admit_general_part1` and `is_general_part1_profile` cannot read tile-header
marker bodies, so they still refuse tile-header coding, quantisation and
progression markers and do not check quantisation against the transform. The
current envelope is:

| Construct | Admitted now |
|---|---|
| Codestream | Classic Part 1; Part 2 capabilities and HT refused |
| Tiling | Any tile grid at any image and tile origin; any number of tile-parts per tile in TPsot order, interleaved between tiles, with TNsot exact or zero (A.4.2, pages 39–40) |
| Components | Any count, any sampling separation, signed or unsigned, 1 to 16 bits; a tile-component may hold no samples (equation B-12, page 82), so a tile may carry no packets at all |
| Transform | Reversible 5-3 or irreversible 9-7 at any decomposition count |
| Component transform | None, or the transform that matches the wavelet (RCT with 5-3, ICT with 9-7) on components 0 to 2 |
| Coding style | Main- and tile-header COD and COC with the A.6 precedence; each tile may differ, but within one tile every component must resolve to the same style |
| Quantisation | Main- and tile-header QCD and QCC with the A.6 precedence; none with 5-3, scalar derived or expounded with 9-7, checked per tile-component |
| Progression | Any order per tile, with main-header POC and tile-header POC segments spread over tile-parts |
| Packet headers | In the bit stream, or packed in PPM or PPT segments (A.7.4 and A.7.5, pages 59–60) |
| Precincts | Default or explicit |
| Layers | Any count of at least one |
| Packet markers | SOP and EPH; PLM and PLT lengths; TLM |
| Code-block style | Every Part 1 style bit |

Refusals are typed. Region-of-interest scaling (RGN), coding styles that
differ between the components of one tile, scalar quantisation with the 5-3
transform, no quantisation with the 9-7 transform, image-components that
hold no samples, tiles with no tile-parts, and precision above 16 bits return
`Unsupported` naming the construct. One gap remains in the shared walker:
RPCL and PCRL progression over a component whose sampling separation is not
a power of two is refused as invalid input, although the standard permits it. Structural violations the standard
forbids, such as zero quality layers, a zero sampling separation, a zero
precinct exponent above resolution zero, a component transform over fewer
than three components or over components 0 to 2 with unequal precision or
sampling (G.2 and G.3, pages 154–155), a tile index outside the grid,
tile-parts out of TPsot order, a TNsot that is neither zero nor the count of
the tile's tile-parts, or fewer quantisation values than the tile-component's
sub-bands, return `InvalidInput`.

## Tier-2 walk

The path reuses the shared packet walker rather than a second implementation.
That walker already resolves progression volumes from COD and main- and
tile-header POC (ISO/IEC 15444-1:2024 B.12, PDF pages 96–100), derives the
absolute precinct and code-block partitions (B.6 and B.7, pages 86–88), and
decodes packet headers with tag trees, Lblock state and SOP/EPH framing
(B.10, pages 88–96). It concatenates each tile's tile-part bodies, reads
packet headers inline or from the PPM or PPT collection that belongs to the
tile-part (A.7.4 and A.7.5, pages 59–60), and counts SOP sequence numbers per
tile across its tile-parts (A.8.1, pages 60–61). For the general path the
walker takes each tile's component styles and quantisation from the resolved
effective header state.
A tile-component with no samples, like an empty resolution, has no precincts
and so no packets (B.6, equation B-16, pages 86–87). A progression volume
whose packets in a tile all fall in such tile-components or resolutions
schedules nothing there; the general walker skips it, while the profile
routes keep refusing it. A tile-part with no packet headers has a zero Nppm
(A.7.4, pages 59–60), and a PPM segment may end just after that field.
Profile routes grant the walker narrow precinct-grid permissions; the general
admission grants a dedicated permission instead, and the walker's precinct
topology validates every grid it then walks.

## Reconstruction and tile assembly

Code-blocks are decoded by the classic Tier-1 decoder with the declared
style. For 9-7, each coefficient is dequantised from the sub-band step size
of equation E-3 with the reconstruction parameter one half (E.1.1, pages
129–130); derived step sizes follow equation E-5. Coefficients are placed in
the tile-component's sub-band layout and synthesised by one origin-aware
reconstructor for both transforms (F.3, pages 132–143): every level runs the
inverse 5-3 or 9-7 at the parity of its absolute resolution origin, and a
one-sample row or column at an odd coordinate is halved as the 1D_SR
procedure requires (F.3.6, page 140). Reversible synthesis is checked
integer arithmetic; irreversible synthesis must stay finite.

When COD selects a component transform, the inverse RCT or ICT is applied to
components 0 to 2 after synthesis (G.2 and G.3, pages 154–155). The inverse
DC level shift then applies to unsigned components only (G.1.2, pages
153–154). Irreversible samples are rounded to the nearest integer, and every
sample is clamped to its component's declared range before packing; clamping
only affects non-conforming or lossy reconstructions.

Each tile is decoded on its own, with its own effective coding style,
quantisation, progression and component transform. Its tile-components are
then stitched into image-component planes on each component's grid (B.2 and
B.3, equations B-12 and B-13, pages 79–82): a tile-component lands at its
offset from the image-component origin, so tiles fill each plane exactly
once. A tile-component with no samples has no place in the plane and
contributes nothing. Planar output reports per-component origins and dimensions, and
interleaved output is refused when they differ from the image.

## Limits

- Each component plane is bounded to 64 Mi samples, as for profile routes.
- One request is bounded to 256 Mi decoded samples across the components it
  must reconstruct, which keeps the 32-bit working set at or below 1 GiB.
- Code-block magnitude bit-planes are bounded by the classic Tier-1 store;
  codestreams that need more are refused rather than truncated.
- All arithmetic on header-derived geometry is checked. Allocation follows
  validated geometry only.
- Component selection reconstructs the selected components, plus components 0
  to 2 when a selected component depends on the component transform.

## Staging

| Increment | Adds |
|---|---|
| 1 | This document; single-tile 5-3 admission and decode |
| 2 | Irreversible 9-7 with the irreversible component transform, any origin, subsampling |
| 3 | Multiple tiles and tile-parts, PPM, PPT and tile-header markers |
| 3b | Tile-components with no samples in any tile grid (current envelope, above) |
| 4 | RGN max-shift and heterogeneous COC and QCC |
| 5 | Precision above 16 bits, up to 32-bit samples |
| 6 | Qualification against the reviewed conformance evidence |

Partial decode, HTJ2K and JP2 presentation are outside this path.

## Testing

Tests use a project-authored synthetic encoder, compiled only for tests and
the `test-fixtures` feature, that writes codestreams with every admitted
construct: tile grids at any origin, tile-parts in tile-major or interleaved
order with exact or zero TNsot, packet headers in the bit stream or in PPM or
PPT segments, tile-header COD, COC, QCD, QCC and POC, each progression
order, main-header POC volumes, tile-components and whole tiles with no
samples, POC volumes that schedule no packet in some tile, default
and explicit precincts, code-block contributions split across several quality
layers, SOP and EPH, each code-block style bit, main-header QCC and COC, odd
image and tile origins, one-sample rows and columns at odd coordinates,
subsampled components, the reversible and irreversible transforms with
derived and expounded quantisation, and both component transforms. The
encoder applies the informative forward procedures of Annex F, F.4, on
absolute coordinates. Reversible decodes must equal the encoder's input
exactly, and irreversible decodes, including those through the irreversible
component transform, must stay within one sample value of it, so no external
codec is used as an oracle. Refusal tests cover each staged construct,
and truncation, tile-part order, TNsot and damage tests confirm the path fails
closed.

## References

ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: Annex A, A.4.2, A.6.1–A.6.6,
A.7.4, A.7.5 and A.8 (PDF pages 39–61); Annex B, B.2, B.3 and B.6–B.12,
including equations B-12 and B-16 (pages 79–100); Annex E, E.1
(pages 129–130); Annex F, F.3 (pages 132–143) and the informative F.4 (pages
143–153) used by the test encoder; Annex G, G.1.2, G.2 and G.3 (pages
153–155).
