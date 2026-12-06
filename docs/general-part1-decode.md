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

Admission is a pure function of the parsed main and tile headers. It does not
read packet data; damaged or truncated packet data still fails during decode
with a typed error. The current envelope is:

| Construct | Admitted now |
|---|---|
| Codestream | Classic Part 1; Part 2 capabilities and HT refused |
| Tiling | One tile in one tile-part, any image and tile origin |
| Components | Any count, any sampling separation, signed or unsigned, 1 to 16 bits |
| Transform | Reversible 5-3 or irreversible 9-7 at any decomposition count |
| Component transform | None, or the transform that matches the wavelet (RCT with 5-3, ICT with 9-7) on components 0 to 2 |
| Coding style | One effective style for every component; main-header COC that repeats it |
| Quantisation | Main-header QCD with per-component main-header QCC; none with 5-3, scalar derived or expounded with 9-7 |
| Progression | Any order, with main-header POC volumes |
| Precincts | Default or explicit |
| Layers | Any count of at least one |
| Packet markers | SOP and EPH; PLM and PLT lengths; TLM |
| Code-block style | Every Part 1 style bit |

Refusals are typed. Tile-header COD, COC, QCD, QCC and POC, packed packet
headers (PPM, PPT), region-of-interest scaling (RGN), multiple tiles or
tile-parts, heterogeneous component styles, scalar quantisation with the
5-3 transform, components whose tile-component holds no samples and
precision above 16 bits return `Unsupported` naming the construct.
Structural violations the standard forbids, such as zero quality layers, a
zero sampling separation, a zero precinct exponent above resolution zero, or
a component transform over fewer than three components or over components 0
to 2 with unequal precision or sampling (G.2 and G.3, pages 154–155), return
`InvalidInput`.

## Tier-2 walk

The path reuses the shared packet walker rather than a second implementation.
That walker already resolves progression volumes from COD and main-header POC
(ISO/IEC 15444-1:2024 B.12, PDF pages 96–100), derives the absolute precinct
and code-block partitions (B.6 and B.7, pages 86–88), and decodes packet
headers with tag trees, Lblock state and SOP/EPH framing (B.10, pages 88–96).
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

With one tile, the tile is the image. Each component plane covers its
tile-component on its own grid (B.2, equation B-12, pages 79–81), so planar
output reports per-component origins and dimensions, and interleaved output
is refused when they differ from the image. Multi-tile assembly is a later
increment: it will decode each tile with its own effective markers and stitch
tile-components on the reference grid.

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
| 2 | Irreversible 9-7 with the irreversible component transform, any origin, subsampling (current envelope, above) |
| 3 | Multiple tiles and tile-parts, PPM, PPT and tile-header markers |
| 4 | RGN max-shift and heterogeneous COC and QCC |
| 5 | Precision above 16 bits, up to 32-bit samples |
| 6 | Qualification against the reviewed conformance evidence |

Partial decode, HTJ2K and JP2 presentation are outside this path.

## Testing

Tests use a project-authored synthetic encoder, compiled only for tests and
the `test-fixtures` feature, that writes single-tile codestreams with every
admitted construct: each progression order, main-header POC volumes, default
and explicit precincts, code-block contributions split across several quality
layers, SOP and EPH, each code-block style bit, main-header QCC and COC, odd
image and tile origins, one-sample rows and columns at odd coordinates,
subsampled components, the reversible and irreversible transforms with
derived and expounded quantisation, and both component transforms. The
encoder applies the informative forward procedures of Annex F, F.4, on
absolute coordinates. Reversible decodes must equal the encoder's input
exactly, and irreversible decodes must stay within one sample of it, so no
external codec is used as an oracle. Refusal tests cover each staged construct, and truncation and
damage tests confirm the path fails closed.

## References

ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: Annex A, A.4.2 and A.6.1–A.6.6
(PDF pages 39–56); Annex B, B.2 and B.6–B.12 (pages 79–100); Annex E, E.1
(pages 129–130); Annex F, F.3 (pages 132–143) and the informative F.4 (pages
143–153) used by the test encoder; Annex G, G.1.2, G.2 and G.3 (pages
153–155).
