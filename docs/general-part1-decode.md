# General Part 1 decode path

The general Part 1 path decodes classic Part 1 and HTJ2K codestreams
(including [HTMIX](htmix-decoding.md))
inside a construct-based admission envelope, deriving each behaviour from the
standard rather than from a profile. This document is its design record. The
public contract for each admitted request lives in the
[decoder profile contracts](decoding-profiles.md#general-part-1-component-decode).

## Place in the decode route

The general decoder reconstructs components of raw J2K and HTJ2K
codestreams and [JP2 and JPH files](jp2-presentation.md#component-mode).
For specific in-memory component-zero selections its
[domain adapter](decoding-profiles.md#general-part-1-component-decode)
preserves the samples before the inverse component transformation.
A quality-layer limit bypasses those full-image admissions.
[General presentation](jp2-presentation.md#general-presentation) resolves
rendered channels. Full-image rendering refuses explicit layer limits.

Partial requests can select the whole image, a region or a tile, at full or
reduced resolution, for all or selected components, with or without a
quality-layer limit. A reduction synthesises only the retained levels. A
region or tile reads packets only from intersecting tiles and decodes only
the code-blocks whose coefficients reach it through the synthesis filters
(ISO/IEC 15444-1:2024 Annex F). No partial request crops a full decode.
Inspection classifies the input. `decode_shape` checks a particular request,
which can still fail when reconstructing samples.

## Open-once source, cancellation and threading

`SourceDecoder<S>` serves the general path from a positioned
`CodestreamSource` without holding the codestream in memory. Opening scans the
main header and every tile-part header once with the `Part1SourceIndex`
scanner under the same `Part1SourceIndexLimits`. A final tile-part whose
Psot is zero runs to the EOC that ends the source (ISO/IEC 15444-1 A.4.2).
Only the index additionally requires Part 1 inspection. The scan checks
the tile-part sequence against any TLM and the packet organisation markers,
then admits the retained header bytes as the in-memory path does. The decoder keeps those compact header bytes, the parse whose
marker offsets index them, the admission and each tile-part payload's source
position. A request plans from them without a read, then reads only the
tile-part payloads of the tiles it needs, validating each span against the
tile-parts the request retains. Requests take `PartialDecodeOptions` and are
served by the general path alone, with the component domain the options
name; where `decode_partial` serves a raw codestream through the general
path, the two return the same image.

Cancellation is a caller-owned `AtomicBool`. The general decode checks it
before each tile and before each code-block, and a set flag ends the decode
with `J2kError::Cancelled`. Caller-owned targets are validated first and
written only after a complete decode, so a cancelled or failed request leaves
them unchanged. The `_with_stop` methods of `SourceDecoder` and
`SourceFileDecoder` take a flag, and so do `decode_with_stop`,
`decode_partial_with_stop` and `decode_rendered_partial_with_stop` in memory.
A rendered decode checks it once more before it converts colours, which then
run to their end.

`DecodeLimits::max_threads` (zero invalid, capped at
`DecodeLimits::BUILT_IN_MAX_THREADS`) lets one general decode use that many
threads, the calling thread and helper threads, counted by one budget that
every level of the decode shares. A budget set with
`DecodeLimits::with_max_threads`, or written to the field as a value other
than one, is honoured exactly. Left at its default, which reads as one, the
budget is the parallelism of rayon's current pool: in a build with
the `parallel` feature, the number of threads in rayon's current pool (the
global pool, or the pool whose `install` runs the call), and one otherwise,
capped likewise. `DecodeLimits::decode_threads` reports it. Tile workers are
the path's own scoped threads. Threads that join the work of a tile the
calling thread decodes are jobs of rayon's current pool, in a build with the
`parallel` feature, when that pool has room for them beside the calling
thread, so a decode does not start a thread for each pass it shares. The
calling thread then waits for those jobs, so a pool kept busy by other work
delays it. Threads that join a tile worker's tile, and all of them when the
pool lacks room, are scoped threads: a tile worker never waits for a pool
whose threads may all be waiting for tile workers. A caller running several
decodes at once, such as from a rayon parallel iterator, should still set a
budget. Needed tiles take threads first, at most
one each. Workers take tiles in order, each with its own packet scope and
workspace, and output is stitched per tile. Threads still spare when a tile
reconstructs a component join it in two places:

- Code-blocks. A thread takes code-blocks in contribution order, each into
  its own decode workspace, and places each into the subband planes, which
  no two code-blocks share, recording the band's peak magnitude as a
  maximum. A tile shares its code-blocks only when it has at least eight per
  thread.
- Whole-plane synthesis. Each decomposition level's horizontal pass splits
  among threads by rows and the vertical pass by groups of columns. A worker
  gathers adjacent columns into a strip and synthesises each independently.
  With an accelerated transpose, a full 16-column strip of `i32` or
  `f32` can use the idle line buffer to transfer up to 32 rows at a time.
  Short buffers, narrower strips and other sample types use direct copies.
  A 9-7 worker checks the input row and output column for finite values
  with a reduction over the slice.
  The 5-3 and 9-7 line forms in the transform crate use the same arithmetic
  as the serial plane transforms, including the bounded form of 5-3 where
  the coefficients permit it. A level shares only with at least
  65,536 samples and 64 columns per thread. Windowed synthesis stays on one
  thread.

For a serial whole-plane 9-7 pass on `f32`, the transform crate can
use [AVX-512F](testing.md#kernel-inventory) after checking the host and
geometry. Both axes must start low, the width must be a multiple of 32
and the height must be even from 4 to 32,768. Horizontal synthesis
writes its output directly into the interleaved row positions, charging
row placement to the horizontal timer. Vertical synthesis processes
contiguous rows, advancing up to two new pairs per sweep and leaving
four unfinished rows in place. The vertical timer includes finite checks
on completed samples. A non-finite result triggers the usual ordered
scan for its location. Other CPUs and shapes keep the portable path.

Spare threads also set a tile's coefficient planes to zero, one plane to a
thread, after the calling thread reserves them, so that the first touch of
fresh pages is shared. Interleaved output of three components of one or two
bytes and at least 131,072 pixels is written once, without zeroing it first,
in at most as many rayon jobs as the budget allows.

Every code-block, line and tile is therefore computed exactly as on one
thread, so threaded output equals serial output bit for bit. A thread the
operating system refuses only lowers the parallelism: no further thread is
requested, and the threads already running finish the work. After a failure
no thread starts a tile or code-block beyond the earliest failing one, so a
threaded decode reports the error a serial decode reports; a 9-7 level
refuses a non-finite sample, and a checked 5-3 level an overflow, with the
same error whichever line meets it. `decode`, `decode_partial` and their
caller-output forms honour it on the general path and its domain adapter;
builds without `std` decode serially.

The transform crate's `full` module has its own parallel whole-plane
synthesis, which this path does not reuse. It runs on rayon's global pool
behind the `parallel` feature, so one decode's `max_threads` budget could
neither bound it nor share it with the tile and code-block workers. Its 5-3
lines also return no overflow refusal, where the checked 5-3 synthesis of
components above 16 bits must refuse one, and it has no `f64` form for the
tiles that reconstruct 9-7 components in `f64`.

The serial whole-plane 5-3 and 9-7 transforms lift adjacent samples across
rows for levels up to 32,768 rows high. They permute whole rows in place,
using one row of the existing line scratch and a 4 KiB bitset on the stack
to track visited rows. Taller levels use one column at a time. Neither
traversal touches padding between rows.

A `SourceDecoder` keeps what its requests learn and allocate, shared by its
threads and by concurrent requests. The first decode of a tile for a set of
quality layers and components resolves the tile's coding styles, Maxshift
values and precinct topology and parses its packet headers, and keeps them,
with the tile's code-block contributions as source ranges, as the tile's
plan. A later request with the same tile, layers and components still reads
the tile's payloads, the same bytes a fresh decode reads, but takes the plan
instead of parsing the packet headers again. Coefficient planes and each
worker's code-block, line and window synthesis storage are kept for later
requests too. Plans are kept up to 16 MiB and storage up to 64 MiB, counted
by allocation capacity; past either bound the least recently used plan is
dropped, and storage that would exceed it is freed. `retained_bytes`
reports what is kept and `release_retained` frees it. Nothing kept changes a
decoded sample, an error or the bytes a request reads.

With `std`, `Part1DecodeWorkspace` retains up to 64 MiB of coefficient
planes and per-thread scratch. It holds no tile plans. Prepared execution
uses that workspace even when an index supplies the tile plans.
`SourceDecoder` manages its own storage. See
[caller-owned output](caller-owned-output.md#validation-failures-and-reuse)
for the memory calls that can reuse scratch.

`SourceDecoder` methods ending in `_with_work` report `Part1DecodeWork`,
including decoded code-blocks, coefficients and synthesis operations.
`execute_prepared_part1_decode` reports the same counts for the same
request when collection is enabled, and zeroes by default. Counts depend
on the reconstruction requested, independently of thread budget and reuse.

## Admission

Admission is a function of the main and tile-part headers. It does not
read packet data; damaged or truncated packet data still fails during decode
with a typed error. `admit_general_part1_codestream` and
`is_general_part1_codestream` take the codestream bytes as well as the parsed
markers, resolve the effective COD, COC, QCD, QCC, RGN and POC of every tile
(A.6, PDF pages 43–56), and check each tile's coding styles, quantisation,
Maxshift values and progression volumes. Decode, `decode_shape` and
inspection use them. Inspection, which every decode and `decode_shape` runs
first, parses and admits once, and the request decodes or reports its shape
from that admission. An admission records the SIZ, length and marker count
of the codestream it was resolved from, and the planned decode refuses one
resolved from another codestream as invalid input. Admission resolves each tile's coding styles and quantisation in
one pass over its marker lists, so its work is linear in tiles times
components, and it refuses more than 4 Mi tile-components before resolving
any tile. The older header-only `admit_general_part1` and
`is_general_part1_profile` cannot read marker bodies after the main-header
coding styles, so they still refuse tile-header coding, quantisation and
progression markers and any RGN, refuse POC when a component's sampling
separation is not a power of two, and do not check quantisation against the
transform. The current envelope is:

| Construct | Admitted now |
|---|---|
| Codestream | Classic Part 1, or HTJ2K whose CAP marker declares only Part 15 capabilities (ISO/IEC 15444-15 8.2 and A.3.2, PDF pages 31 and 36), with any code-block population and the classic, HT or mixed styles it permits ([HTMIX decoding](htmix-decoding.md)); a codestream whose only Part 2 extensions are the [component transforms](part2-component-transforms.md), the [point transforms](part2-point-transforms.md), [variable DC offsets, variable scalar quantisation and precinct lengths](part2-offsets-and-deadzones.md), [trellis coded quantisation](part2-trellis-quantisation.md), [arbitrary decomposition](part2-arbitrary-decomposition.md), [symmetric kernels](part2-symmetric-kernels.md), [precinct-dependent quantisation](part2-precinct-quantisation.md), the [early bypass](part2-block-coder.md), and [visual masking](part2-visual-masking.md); one that uses another Part 2 extension refused by the extension's name ([Part 2 signalling](part2-signalling.md)); one that only declares Part 2 capabilities in SIZ refused likewise, unless it otherwise matches an algorithmic baseline profile |
| Tiling | Any tile grid at any image and tile origin; any number of tile-parts per tile in TPsot order, interleaved between tiles, with TNsot exact or zero (A.4.2, pages 39–40) |
| Components | Any count, any sampling separation, signed or unsigned, 1 to 32 bits (SIZ allows up to 38, A.5.1, page 47), with precision and signedness that may differ between components; a tile-component may hold no samples (equation B-12, page 82), so a tile may carry no packets at all |
| Transform | Reversible 5-3 or irreversible 9-7 at any decomposition count, or the [kernels](part2-symmetric-kernels.md) of a Part 2 codestream |
| Component transform | None, or the transform that matches the wavelet (RCT with 5-3 or a reversible kernel, ICT with 9-7 or an irreversible one) on components 0 to 2, which must then share one wavelet; a transform that a classic codestream flags for its one component is ignored |
| Coding style | Main- and tile-header COD and COC with the A.6 precedence; tiles and the components of one tile may differ in decomposition levels, code-block size and style, wavelet transform and precincts |
| Quantisation | Main- and tile-header QCD and QCC with the A.6 precedence, and [QPD and QPC](part2-precinct-quantisation.md) of Part 2; none with 5-3, scalar derived or expounded with 9-7, checked per tile-component |
| Region of interest | Maxshift RGN (Srgn 0) in the main header and the first tile-part header of a tile, at most one per component in each header; a tile RGN overrides the main one for its component (A.6.3, pages 51–52) |
| Progression | Any order per tile, with main-header POC and tile-header POC segments spread over tile-parts; RPCL and PCRL only over components whose sampling separations are powers of two (B.12.1.3 and B.12.1.4, page 97) |
| Packet headers | In the bit stream, or packed in PPM or PPT segments (A.7.4 and A.7.5, pages 59–60) |
| Precincts | Default or explicit |
| Layers | Any count of at least one |
| Packet markers | SOP and EPH; PLM and PLT lengths; TLM |
| Code-block style | Every Part 1 style bit in Part 1 codestreams, with the [early bypass](part2-block-coder.md) of Part 2. In HTJ2K the [population and style](htmix-decoding.md#admission-by-population) determine whether the tile-component uses classic blocks, HT blocks or both (ISO/IEC 15444-15 A.4, Tables A.3 and A.4, PDF pages 37–38). |

In HTJ2K a MIXED declaration with mixed style lets the packet walker
determine each code-block's method. The same style under HTONLY means
every block is HT. HTONLY excludes classic style. Mixed style under
HTDECLARED and reserved style bits return `InvalidInput`. HT style allows
the vertically causal context bit. If no contribution ever establishes
the method of a mixed block, a request that needs it fails during
reconstruction with `Unsupported` (`Tier1Decode`, see [limits](#limits)).

RGN styles other than Maxshift, a sub-band whose
magnitude bit-planes (equation E-2, page 129), with any Maxshift value added,
exceed the classic Tier-1 store of 30, scalar quantisation with the 5-3 transform, no quantisation with the 9-7
transform, image-components that hold no samples, more than 4 Mi
tile-components, and precision above 32 bits return `Unsupported` naming the
construct.
Structural violations the standard forbids return `InvalidInput`: zero
quality layers, a zero sampling separation, a zero precinct exponent above
resolution zero, a component transform over two components or over
components 0 to 2 with unequal sampling or wavelet transform, or with unequal
precision unless a classic codestream uses the reversible transform and each
is at most 16 bits
(G.2 and G.3, pages 154–155), an RGN for a component outside SIZ, repeated
for one component in one header or placed after the first tile-part of its
tile, an RPCL or PCRL volume over a component whose sampling separation is
not a power of two, a tile index outside the grid, a tile with no tile-parts
(B.11, page 95), tile-parts out of TPsot
order, a TNsot that is neither zero nor the count of the tile's tile-parts,
or fewer quantisation values than the tile-component's sub-bands.
Admission checks progression volumes against the same separation rule as
the walker, and every sub-band against the same bit-plane bound, so
inspection never reports such a codestream as supported.

### Scalar-derived quantisation

For irreversible decoding, Table A.30 of ISO/IEC 15444-1:2024 (PDF page 53)
limits the exponent carried by QCD or QCC to five unsigned bits. A derived
declaration carries only the LL step. After applying the coding and
quantisation overrides of the tile-component (A.6.4–A.6.5, pages 52–54),
the decoder uses the actual sub-band depths (F.3.1, pages 132–133).
Equation E-5 (E.1.1.1, page 130) keeps the mantissa and lowers the exponent
by one for each level finer than the coarsest. The result can be negative.
The decoder uses that signed value for both the magnitude count and the
step size (E-1 to E-4, pages 129–130). It never derives hypothetical steps
for deeper levels that the declaration does not serve.

The effective magnitude count before Maxshift can be zero. With an LL
exponent of zero and two decompositions, the finest exponent is −1. Three
guard bits then leave one plane, two leave zero and one gives a negative
count. The decoder rejects a negative count in a Part 1 decomposition at
the effective QCD or QCC, even on a reduced decode. Clamping the exponent
to zero would add a plane and halve the step, which can also move a
background coefficient across the Maxshift threshold (H.1, page 156).

With zero planes the band contributes only zeros. This also applies to
an explicit step, for example an HH exponent of zero with one guard bit.
The packet reader applies any precinct override before checking for a
classic coding pass or an HT contribution with data in such a band. It
rejects either as invalid input (B.10.5, page 92). HT placeholder passes
carry no data (ISO/IEC 15444-15:2019 B.1–B.3, pages 40–41). The decoder
checks the count before Maxshift because there are no magnitude bits to
recover after realignment (H.1, page 156). The shifted count still has to
fit the coefficient store.

The low-level `parse_component_quantization` and profile-specific packet
interfaces expose unsigned exponents. They return `Unsupported` for a
negative derived step that they cannot represent. For reversible HT,
the profile-specific packet interfaces report the exponent plus one
before Maxshift for bands with positive capacity. They check for zero
using the declared guard bits. General decoding, including from a
positioned source, resolves signed steps independently.
The [general encoder](general-encode.md) continues to require non-negative
derived exponents.

The reviewed Part 1 retrieval revision is
`34e5d1639b9f121807e620c001893ca9d2c8f977`.
The same arithmetic applies to the existing whole-level depth and precinct
rules of Part 2 (Table A.12, PDF page 32, and F.2.4, pages 75 and 78,
Table F.2). Retrieval `cfb91bb6371f797e23b4a589faa555746fef4be6` identifies
ISO/IEC 15444-2:2023 on PDF pages 1 and 3 despite its 2021 catalogue label.

## Tier-2 walk

The path reuses the shared packet walker rather than a second implementation.
That walker already resolves progression volumes from COD and main- and
tile-header POC (ISO/IEC 15444-1:2024 B.12, PDF pages 96–100), derives the
absolute precinct and code-block partitions (B.6 and B.7, pages 86–88), and
decodes packet headers with tag trees, Lblock state and SOP/EPH framing
(B.10, pages 88–96). It concatenates each tile's tile-part bodies, reads
packet headers inline, from the PPM collection of the tile-part, or from the
PPT collection of the tile, which may sit in an earlier tile-part than the
packets it describes (A.7.4 and A.7.5, pages 59–60) or in one of several last
tile-parts without data. A packet without data past the last body of its tile
may be in any tile-part from there on that has or follows both its header and
the POC that schedules it (A.6.6, page 54), so a POC of a later tile-part
without data applies to headers in an earlier one. The walker counts SOP
sequence numbers per tile across its tile-parts (A.8.1, pages 60–61). For the
general path the walker takes each tile's component styles, quantisation and
Maxshift values from the resolved effective header state. Each component
contributes packets only at the resolutions its own decomposition levels define,
and the position-driven orders test precinct positions with each component's own
levels (B.12.1, pages 96–98). A Maxshift value adds its shift to the
magnitude bit-planes of every sub-band of its tile-component (H.1, page 156,
with equation E-2).
A tile-component with no samples, like an empty resolution, has no precincts
and so no packets (B.6, equation B-16, pages 86–87). A progression volume
whose packets in a tile all fall in such tile-components or resolutions
schedules nothing there; the general walker skips it, while the profile
routes keep refusing it. A POC segment may also describe more volumes than
the codestream holds (B.12.3, page 99): the general walker skips a volume
whose packets earlier volumes have all scheduled, and its ledger still
requires every packet of the tile exactly once. A tile-part with no packet headers has a zero Nppm
(A.7.4, pages 59–60), and a PPM segment may end just after that field.
Profile routes grant the walker narrow precinct-grid permissions; the general
admission grants a dedicated permission instead, and the walker's precinct
topology validates every grid it then walks.

## Reconstruction and tile assembly

Classic code-blocks are decoded by the classic Tier-1 decoder with the
declared style. HT code-blocks are decoded by the block decoder of
`emuella-j2k-ht` (ISO/IEC 15444-15 clause 7, PDF pages 13–31). A code-block
may carry several HT sets across its quality layers; each set's cleanup pass
lies at the bit-plane S_blk that B.3 (PDF pages 40–41) derives from the
code-block's missing most significant bit-planes and the HT sets before it. The path decodes
the last included set whose cleanup segment is not empty, its cleanup pass
and any SigProp and MagRef passes, and an empty last set falls back to the
set before it; a code-block with no such set decodes as zero. A set whose
cleanup pass would lie below the sub-band's least significant bit-plane
(ISO/IEC 15444-1:2024 E.1, equations E-7 and E-8, PDF pages 129–131) is
refused as invalid input. With `std`, a set's cleanup pass first uses
the crate's native cleanup kernel with scalar, AVX2, AVX-512 or NEON
support. Its MagSgn input includes the prefix and the one
`0xFF` byte that ISO/IEC 15444-15 clause 7.1.2 lets a decoder read past it. Its result is
kept only where it is certainly that of the project-authored cleanup pass
in `code_block.rs`: the segment passes that pass's length, `Scup` and
prefix checks, no MagSgn byte after `0xFF` has its stuffing bit set, the
MagSgn reads end before the appended byte is used up, and no magnitude
reaches the `i32` coefficient store's bound. Anywhere else, including every
refusal by the kernel, the project-authored pass decodes the set, so each
output and refusal is that pass's. The SigProp and MagRef passes are always
project-authored, and builds without `std` decode the cleanup pass with the
project-authored pass alone. Of the native kernel's storage, a worker keeps
only its copy of the MagSgn prefix between sets, counted by allocation
capacity with the rest of its code-block storage. Where the kernel's backend
de-stuffs the MagSgn bytes into prepared storage (AVX2 with BMI2, and NEON),
the general path allocates that storage for each set and frees it after that
set: it does not carry the storage from one set to the next, although the
kernel's prepared type can take reused storage. A set with a cleanup pass
alone skips the sample state that SigProp and MagRef passes refine.
The [scalar reader](architecture.md) can write coefficients directly
to the existing placement scratch for a complete block of octets up
to 64 columns with at most 14 skipped bitplanes. With automatic
selection on a [suitable x86-64 host](testing.md#kernel-inventory),
the vector reader can instead write complete pairs of 64-column rows
at all supported depths. Both use the retained MagSgn buffer. Other
native paths convert in place. The result uses the doubled magnitudes the
project-authored pass writes, `±(2 mu + 1) << (M_b - 1 - S_blk)`, halved
toward zero for 5-3 and with the set's largest magnitude only where
synthesis needs it, under the same acceptance conditions. A slot of a
reversible component of at most 16 bits that is selected, outside the
component transform, unsynthesised and uncropped returns its coefficients
as its samples, so each code-block is packed into the component's samples
as it is placed, as packing the whole plane afterwards would pack it, and
the plane stays unset. The decoded magnitudes then follow the same
Maxshift realignment, dequantisation and synthesis as classic code-blocks.
For 9-7, each coefficient is dequantised from the sub-band step size
of equation E-3 with the reconstruction parameter one half (E.1.1, pages
129–130); derived step sizes follow equation E-5. Coefficients are placed in
the tile-component's sub-band layout and synthesised by one origin-aware
reconstructor for both transforms (F.3, pages 132–143): every level runs the
inverse 5-3 or 9-7 at the parity of its absolute resolution origin, and a
one-sample row or column at an odd coordinate is halved as the 1D_SR
procedure requires (F.3.6, page 140). Reversible synthesis is checked
integer arithmetic; irreversible synthesis must stay finite. Each
tile-component uses its own effective coding style, so the components of one
tile may use different transforms and decomposition levels.

A tile-component with a Maxshift value s is realigned after Tier-1 decoding
and before dequantisation (H.1, page 156). A coefficient whose decoded
magnitude reaches 2^s belongs to the region of interest and is divided by
2^s; every other coefficient is background and keeps its value. For 9-7 the
reconstruction offset of equation E-6 follows the lowest decoded bit-plane
through the division; when every bit-plane of the realigned magnitude was
decoded, the offset is one half at plane 0. For 5-3 the reversible
reconstruction of equation E-8 is realigned the same way.

When COD selects a component transform, the inverse RCT or ICT, chosen by
the wavelet transform that components 0 to 2 share, is applied to them after
synthesis (G.2 and G.3, pages 154–155). The inverse
DC level shift then applies to unsigned components only (G.1.2, pages
153–154). Irreversible samples are rounded to the nearest integer, and every
sample is clamped to its component's declared range before packing; clamping
only affects non-conforming or lossy reconstructions.

Precision above 16 bits changes only the sample types. Reversible samples
stay in the checked 32-bit lifting arithmetic, which the 30-plane store
bounds; the inverse RCT, whose chroma sum can exceed 32 bits when each
difference fits, and the inverse DC level shift are evaluated in 64-bit
arithmetic. A wide reconstruction that still leaves the 32-bit working range
is refused as `Unsupported` rather than reported as damage. A
tile whose irreversible components include one above 16 bits reconstructs
all of them, and the ICT, in `f64`, since `f32` cannot hold their magnitudes
exactly; rounding is still to the nearest integer, ties to even. Output
samples take `div_ceil(8)` little-endian bytes, so 17 to 24 bits take three
and 25 to 32 bits four, and signed samples are sign-extended to that width.
The 30-plane store, not the sample width, is the practical bound on lossless
dynamic range: full-range reversible samples fit it up to about 28 bits,
depending on the decomposition, and wider components fit when their
transformed magnitudes do. With an irreversible component above 25 bits the
five-bit exponent of equation E-3 limits how fine its step can be.

Each tile is decoded on its own, with its own effective coding style,
quantisation, progression and component transform. Its tile-components are
then stitched into image-component planes on each component's grid (B.2 and
B.3, equations B-12 and B-13, pages 79–82): a tile-component lands at its
offset from the image-component origin, so tiles fill each plane exactly
once. A tile-component with no samples has no place in the plane and
contributes nothing. Planar output reports per-component origins and
dimensions, and interleaved output is refused when they differ from the
image.

Caller-owned output is written straight into the caller's rows.
`decode_into`, `decode_partial_into` and `SourceDecoder::decode_into` check
the target against the request's description before any tile is decoded,
then keep each needed tile's samples until every tile has decoded and write
them from there to their offsets in the target, interleaving them in a
pixel-interleaved target. Such a decode allocates no image-component planes,
owned image or interleaved copy, and copies each sample once instead of
twice. Because nothing is written until every tile has decoded, a failed or
cancelled request still leaves the target unchanged. Where the checks
before decoding cannot show that the target holds exactly the output that
the owned image would describe, which validation never admits in practice,
the request decodes the owned image and copies it as before, so its output
and any refusal are those of that decode.

Components may also differ in precision and signedness (A.5.1, page 47).
Inspection then reports no single image sample format, but decode and
`decode_shape` resolve the component selection from SIZ. Each plane and its
component information carry that component's own format, while the image
and the shape describe the first selected component. Interleaved output
needs one shared format, so decode and `decode_shape` refuse interleaving
such a selection. A planar caller-owned target sizes each plane from the
descriptors that `decode_component_info` or `decode_partial_component_info`
report, and `decode_into` and `decode_partial_into` validate each plane
against its own descriptor before writing any sample. A planar target
whose planes all take the image's single format returns `InvalidParameter`
naming `plane.sample_format` when a selected component differs.

## Limits

- One request is bounded to 256 Mi decoded samples: those of its window, at
  its resolution, of each component it must reconstruct, whatever the size of
  the image. When any of those components is above 16 bits, every one counts
  twice, since a tile with a wide 9-7 component reconstructs all of its 9-7
  components in `f64`. On an image with a component above 64 Mi samples,
  every component counts the window's size on the reference grid, as the
  retired selective routes counted it. The request is refused before packet
  data is read or sample storage is allocated, and a prepared item when it is
  prepared. `DecodeLimits` lowers the bound.
- A whole-image decode is bounded in addition to components of 64 Mi samples,
  as for profile routes. This holds for `decode`, and for `decode_into` and
  `decode_into_with_workspace` unless the planar component write that the
  retired direct route served takes the request; that write has only the
  256 Mi bound. A single tile of the HTJ2K lossless profile, whose whole image
  the retired `ht-lossless-native` route decoded at any size, also has only
  the 256 Mi bound, and `decode_shape` and `decode_component_info` refuse the
  requests on it that the bound refuses. A request with a region or a tile,
  and `decode_partial` without either, has no bound on the component.
- A tile-component's coefficient plane spans its retained resolution, so a
  reduced request holds no coefficient of the resolutions it discards. The
  tiles decoded at once are limited so that their whole planes stay within
  256 Mi samples, which keeps the 32-bit planes at or below 1 GiB. A windowed
  synthesis, below, adds at most half of a whole plane, or twice a smaller
  one up to 512 Ki samples per thread, unless the tile-components hold bands
  in place of their planes and need less than those planes in all.
- A windowed tile-component holds, in place of its whole plane, only the
  rectangle of each band that the window's output depends on, when the decode
  keeps no storage for later requests, when its plane is above 4 Mi samples,
  or when the whole planes of its tile exceed 256 Mi samples. A decode with a
  `SourceDecoder` or a `GeneralPart1Storage` keeps its storage, and holds
  whole planes up to 4 Mi samples for later windows to reuse. A decode that
  keeps none holds the bands of a smaller plane only where the window's
  synthesis, below, would fit beside that plane. Within 256 Mi samples, a
  plane of any size gives way to bands only where the bit-planes, Maxshift
  value and step sizes that the headers declare prove that no coefficient can
  overflow whole synthesis, as those of images of up to 16 bits ordinarily
  do. So neither what is kept nor the size of the plane changes a refusal,
  and what is kept changes neither the synthesis nor the work counted. Above
  256 Mi samples the whole plane is never held: a decode that can only
  synthesise whole, such as that of a reversible component above 16 bits, or
  of coefficients too large for a windowed synthesis, is refused.
- Those rectangles follow the window, not the code-blocks they lie in. In a
  tile whose whole planes exceed 256 Mi samples, one component after another
  holds them with its windowed synthesis and then only its output. A compact
  window needs about five times its samples for that. A window of few rows or
  columns depends on many times its own samples, up to about a hundred for one
  row or column. One tile-component is refused above 8 Gi samples: that
  admits every reversible window of the retired prepared engine, and refuses
  only irreversible windows of a few rows or columns that are tens of
  millions of samples long.
- A small header can make many tiles of many components. The coding style and
  quantisation of a component that a COC or QCC marker segment names are found
  in a table. A tile looks singly only at the components that its own header
  names, and at those that have an
  [arbitrary decomposition](part2-arbitrary-decomposition.md#bounds) in it, whose
  sub-bands count towards the bound of 32 Mi. The others are checked together,
  so the rest of the work on the headers follows their length.
- The packets of a tile are parsed whole, whatever the window, with state for
  each code-block of every component, as the retired prepared engine did. A
  sub-band is bounded to 1 Mi code-blocks and a tile to 4 Mi packets. The
  packet state of a tile, over all of its components, is bounded besides to
  2 GiB. Its bytes, those of every sub-band, precinct, tag tree and
  code-block and of the packet schedule, are worked out from the headers with
  the allocator's own overhead, and a tile above the bound is refused before
  any state of its precincts and code-blocks is allocated. The sub-bands of an
  [arbitrary decomposition](part2-arbitrary-decomposition.md#bounds) are listed
  first, within the bound of 32 Mi on those that the headers count. A tile of 256 Mi samples, in components of at least
  4096 samples a side with five decomposition levels, takes about 3 MiB of it
  in 64 by 64 code-blocks, about 0.7 GiB in 4 by 4 code-blocks, and at most
  1.9 GiB in square code-blocks of any size where its precincts are at least
  16 samples a side in every resolution. The same samples in many small or
  thin components take more, since each component has sub-bands and precincts
  of its own, and such a tile may be refused.
- The tiles decoded at once hold no more packet state together than the 2 GiB
  of one tile, on any number of threads. Each thread counts that of the tile it
  takes, and leaves a tile that does not fit beside the others to them, so that
  fewer tiles decode at once. Beside the coefficient planes and the packet
  state, a decode holds its output, the scratch described here and what grows
  with the codestream, such as its parsed headers and the code-block
  contributions that its packets hold.
- The bounded SINGLEHT check in `inspect` and decode walks packets to
  reject contradictions of Ccap^15. It skips MIXED declarations and
  codestreams that allow multiple HT sets. When a band with no magnitude
  planes carries data, the check still follows the packet lengths to detect
  later SINGLEHT contradictions. Packet parsing for decode rejects the
  data. The check sets up at most 192 MiB of packet state, and 64 bytes
  more for each byte of the codestream, over all tiles and over all
  codestreams of a JPH file together.
  It ends before the tile that would exceed this, which takes headers that
  declare far more code-blocks than the codestream has bytes. The decode of a
  tile checks that tile's own packets for the same contradiction, and is the
  only check of a codestream that signals an extension of ISO/IEC 15444-2,
  which is inspected and opened without the walk. The walk that classifies a
  codestream as one of the HTJ2K lossless profile has the same budget of its
  own. A codestream that exceeds it is outside that profile, which decides only
  whether one tile above 64 Mi samples in a component decodes whole, whether
  `decode_htj2k_with_workspace` declines the input, and the detail of a refusal.
- Admission is bounded to 4 Mi tile-components, counting those with no
  samples, which the sample bounds do not reach. Where a codestream uses the
  component transforms of ISO/IEC 15444-2, the components that its CBD marker
  segment declares count instead of those of SIZ when there are more of them.
- Code-block magnitude bit-planes are bounded by the classic Tier-1 store and
  the HT block store, both 30 planes; admission refuses a sub-band that needs
  more (its Part 1 bit-plane count plus any Maxshift, ISO/IEC 15444-1 E.1,
  PDF pages 129–131) rather than truncating it.
- The HTJ2K decoded-pixel claim declares `M_MAGB` 27, the largest MAGB
  parameter Ccap^15 can signal (ISO/IEC 15444-15 A.3.7 and Table A.2, PDF
  pages 35–37) whose bound fits the 30-plane store. By ISO/IEC 15444-15
  8.7.2 (PDF page 32) that bound covers sub-bands of reversible transforms at
  any depth. An irreversible sub-band at decomposition level `n_b` is bounded
  only by `B + ceil(n_b) - 1` planes (8.7.3), so for HT code-blocks in an
  irreversible tile-component with `D` decomposition levels the guarantee is
  `B_MAGB <= 31 - D`. The lock therefore declares a separate HTIRV claim of
  26, which holds for at most five levels and is one too high for each deeper
  level; ISO/IEC 15444-4 6.4 (PDF page 16) permits separate HTIRV and HTREV
  limits, and the qualification runners apply the HTIRV claim when Ccap^15
  bit 5 is set. Admission itself checks the 30-plane store bound above, not
  `M_MAGB`: a sub-band that needs more than 30 planes is refused rather than
  truncated, whatever Ccap^15 declares, and one within it decodes even when
  its HT code-blocks exceed the declared `B_MAGB`. The HTIRV claim therefore
  stops at five decomposition levels; deeper irreversible HT tile-components
  are tracked by [emuella-j2k#171](https://github.com/emuella/emuella-j2k/issues/171) (a
  wider Tier-1 store). No suite revision 25 derived-set codestream has a
  `B_MAGB` above 18, so decoding of larger values rests on the project-authored
  tests below.
- All arithmetic on header-derived geometry is checked. Allocation follows
  validated geometry only.
- Component selection reconstructs the selected components, plus components 0
  to 2 when a selected component depends on the component transform.
- A region decode synthesises, in each tile-component it needs whose output
  is a proper part of the retained tile-component, only the window of each
  resolution level that the output needs (ISO/IEC 15444-1:2024 F.3, PDF
  pages 132–143), through the transform crate's bounded 5-3 and 9-7
  synthesis, and returns exactly the samples that whole synthesis followed by
  a crop returns. A tile-component synthesises whole and is then cropped
  where that bounded synthesis has no exactly equivalent form:
  - when a synthesised resolution starts at an odd column or row (F.3.3 and
    F.3.6), as an odd image or tile origin can make it, because the bounded
    synthesis places every resolution at an even origin;
  - in reversible components above 16 bits, whose checked synthesis must
    refuse an overflow;
  - in a tile whose irreversible components reconstruct in `f64`, which has
    no bounded form; and
  - where the largest magnitudes of the coefficients placed in its bands do
    not prove that whole synthesis stays within `i32` for 5-3 and finite in
    `f32` for 9-7, so that an overflow by any coefficient of the
    code-blocks the window needs is refused. One among the code-blocks it
    does not need goes unseen, on an image of any size, although a decode of
    the whole image refuses it.

  Whole-image requests, and regions that cover a whole tile-component, such
  as a tile, synthesise whole, with the unchecked 5-3 arithmetic where the
  same magnitudes prove that it stays within `i32` and the checked arithmetic
  elsewhere. Except where tile-components hold bands in place of their
  planes, the decode holds each needed tile-component's whole coefficient
  plane while it synthesises a window,
  so a tile-component synthesises windowed only when the window's band copy
  and workspace fit within half of that plane or, where that is more,
  within twice the plane up to 512 Ki samples, half of a tile-component of
  1024 by 1024, or within the 4096 samples of one largest code-block. So a
  narrow tile-component at the edge of a tiled image synthesises the windows
  that a whole one does. Tile-components with planes above 4 Mi samples also
  synthesise windowed, from bands, when the bands of all of them, with the
  largest window storage of each sample type, take no more samples than their
  whole planes. Otherwise a tile-component synthesises whole. Each worker reuses
  its window storage for the next windowed tile-component of the same sample
  type; reversible (`i32`) and irreversible (`f32`) windows keep separate
  storage. Each buffer of it
  grows to the most any window has needed of it, so the worker releases a
  sample type's storage after a synthesis that leaves it holding more than
  the largest window it has synthesised, of either type, needs. Between
  windows, windowing therefore keeps, for each sample type, at most
  half of the largest plane a worker synthesised windowed, or 512 Ki
  samples where that is more, per thread, or the storage of the largest
  window synthesised from bands: at most twice that
  for a thread that has synthesised windows of both types, as a decode of
  reversible and irreversible components can. A synthesis holds at most one
  more such bound while it runs.
- A region decode reads and validates every packet of the tiles it needs,
  as before, and reads no other tile, but entropy decodes only the
  code-blocks of the retained resolutions that the output's synthesis
  support reaches. From the output
  at the retained resolution down to resolution 0, each level widens the
  needed span by the reach of one synthesis level, two interleaved samples
  for 5-3 and four for 9-7 (F.3.8, with the symmetric extension of F.3.7
  reaching no further), and splits it into its low-pass and high-pass
  halves (F.3.3). A code-block is decoded only when it meets the needed
  interval of its band; the others leave their coefficients zero, which no
  returned sample depends on. Whole and windowed synthesis read the same
  decoded code-blocks. Where a tile-component synthesises windowed, every
  needed interval lies inside the transform crate's required region of its
  band (`WindowSynthesisPlan::required_subband_region`), which tests
  assert for every window plan, so every decoded code-block meets that
  region. The required regions add a wider margin in band samples, so
  selecting by them would decode more code-blocks with no effect on the
  output. Reversible components above 16 bits decode every code-block of
  their retained resolutions: they synthesise whole, and their checked
  synthesis must not refuse an overflow that a complete decode would not
  raise.
- A `SourceDecoder` request that takes a kept tile plan reads the tile's
  payloads but does not validate its packet headers again: the plan was
  made by a decode that validated every packet of the tile, and a
  `CodestreamSource` must not change its bytes while the decoder holds it.
  A request holds its own working set plus at most the 80 MiB of plans and
  storage that `SourceDecoder::MAX_RETAINED_BYTES` bounds.
- `general_part1_decomposition_levels` counts, for a request with a region,
  only the tiles that hold a sample of a selected component inside the
  region at full resolution, since no reduction of that region reads another
  tile. The core partial plan passes the request's region or tile, so a
  reduction is bounded by the fewest decomposition levels of the selected
  tile-components in the tiles the request reads, and a whole-image request
  by those in every tile. `general_part1_reduction_limit` counts alike, and
  tells those levels apart from the ones that a reduction can discard, which are
  fewer where [a level splits one
  direction](part2-arbitrary-decomposition.md#what-callers-see).
- Threads are bounded by the budget `DecodeLimits::decode_threads` reports,
  at most `DecodeLimits::BUILT_IN_MAX_THREADS`, and by the needed tiles. Each worker
  holds one needed tile's working set at a time and no two hold the same
  tile, so the working sets held at once never exceed the sum over the
  needed tiles that the aggregate bound above already limits for every
  request. The state of their packets is held to the bound of one tile, as
  above. A decode of tiles below these bounds holds more on more threads: the
  planes and packet state of each tile decoded at once. Beyond them threads
  add only each tile worker's packet scope, code-block
  scratch and the storage of at most one windowed synthesis, bounded as
  above. A thread sharing a tile's code-blocks adds one code-block's decode
  workspace, the scratch one code-block already needs on one thread.
- A worker sharing a synthesis level needs one scratch line in the row pass
  and two in the column pass. It can grow one of the two into a strip of up
  to 16 columns through 16,384 rows, or four through 65,536 rows. Taller
  levels and workers refused that growth use a single column. A strip pads
  each column by one sample when the height is a multiple of eight. The
  largest strip therefore requests 262,160 samples including padding. Its
  growth above the two mandatory lines costs less than 1 MiB per worker for
  `i32` or `f32`, or 2 MiB for `f64`, hence less than 128 MiB across 64
  workers. The allocator can briefly hold the original line during growth.
  Workers release strips at the end of the pass. They do not count towards
  retained workspace or change admission. The level also holds one reference
  per row per column group, with at most one group per 64 columns, so at
  most one sixteenth of the level's bytes.
- A packet may include coding passes whose bytes all arrive in later packets
  (ISO/IEC 15444-1:2024 B.10.7, PDF page 93), so a quality-layer limit can
  leave a classic code-block with included passes but no codeword bytes. Such
  a code-block decodes through the arithmetic decoder's end-of-data fill
  (C.3.4, Figure C.19, PDF page 117), as Tier-1 decodes past the end of any
  segment. A mixed code-block whose contributions all carry no bytes has no
  decided method and stays refused as unsupported (`Tier1Decode`); see
  [HTMIX decoding](htmix-decoding.md).
- Partial work plans follow the route the decode takes and refuse what its
  description refuses. They name the resolution, components and tiles, but no
  packet or code-block work units. On the general path the tiles are exactly
  those the decode reads: every tile for a whole-image request, including one
  whose reduced projection is empty (ISO/IEC 15444-1:2024 B.5, equation B-14,
  PDF page 85), and for a region the tiles whose retained tile-components
  meet the region's projection on some selected component's own grid (B-2
  and B-12), so a subsampled component names no tile that the decode skips.

## Staging

| Increment | Adds |
|---|---|
| 1 | This document; single-tile 5-3 admission and decode |
| 2 | Irreversible 9-7 with the irreversible component transform, any origin, subsampling |
| 3 | Multiple tiles and tile-parts, PPM, PPT and tile-header markers |
| 3b | Tile-components with no samples in any tile grid |
| 4 | RGN Maxshift, heterogeneous COC and QCC, and admission-time checks of RPCL and PCRL separations |
| 5 | Precision above 16 bits, up to 32-bit samples, with admission-time bit-plane checks (current envelope, above) |
| 5b | Components of mixed precision, redundant POC volumes, one bounded admission per decode, and robustness tests |
| 6 | Qualification against the reviewed conformance evidence |
| 7 | Hardening after qualification: one admission per request, admission ownership, predictable termination of a complete final segment, and caller-owned output of mixed formats |
| P4.1 | Whole-image reduced-resolution partial decode (ISO/IEC 15444-1:2024 B.5, equation B-14, pages 85–86) and the codestream component domain before the inverse component transformation (ISO/IEC 15444-4:2024 B.2.3.1.2, page 25) |
| P4.2 | Region and tile partial decode at any reduction, with component selection, quality-layer limits, caller-owned targets and work plans, decoding only the tiles and code-blocks a region needs |
| P4.4 | `SourceDecoder`, an open-once `Send` and `Sync` source decoder with lazy tile-part payload reads; cancellation through a stop flag and `J2kError::Cancelled`; tile threading bounded by `DecodeLimits::max_threads` |
| P5.2 | HT code-blocks in HTONLY HTJ2K codestreams, with every construct above, whole and partial |
| P5.3 | HTDECLARED and MIXED populations and mixed code-blocks (HTMIX), each code-block's method discovered from its packet contributions (ISO/IEC 15444-15 A.4, PDF page 38); HT sets below the least significant bit-plane fall back to an earlier set |
| P4.4b | Included coding passes without bytes decoded through the end-of-data fill (ISO/IEC 15444-1:2024 B.10.7, page 93; C.3.4, page 117); undecided mixed code-blocks refused at decode time; full-image layer limits on raw codestreams; threads that count the calling thread and survive a refused worker |
| P4.4c | Empty raw bypass and predictable-termination segments decoded through the fill, and byteless segmentation-symbol cleanup passes refused as damage where the fill does not decode the 0xA symbol; undecided mixed code-blocks refused end to end only where a request needs them; layer-limited full decodes record their preparation time; a limit at or above the layer count still takes this path |
| P4.5 | Component-mode partial requests and full-image layer limits for JP2 and JPH files whose codestream this path admits, decoded as the codestream is and ignoring presentation boxes; an empty predictable-termination segment is a legitimate pass (ISO/IEC 15444-1:2024 D.4.2, pages 124–125; C.2.8, page 110), not damage |
| P3.1 (route consolidation) | Spare threads within `DecodeLimits::max_threads` decode a tile's code-blocks and synthesise its whole-plane levels, bit-identical to one thread at every thread count |
| P3.2 (route consolidation) | `SourceDecoder` keeps tile plans and decode storage across requests within a bound, reports each request's `Part1DecodeWork`, and is tested to read and validate every packet of the tiles a region reduction needs and no other tile |
| P3.4 (route consolidation) | HT cleanup passes decoded by the native cleanup kernel where its result is certainly the project-authored pass's, which decodes the rest; outputs and refusals unchanged |
| P3.3 (route consolidation) | Caller-owned output written straight from each tile's samples into the caller's rows once every needed tile has decoded, without an owned image or a second copy; kept window storage bounded, for each sample type, by the largest window synthesised |
| P4.6 (route consolidation) | The prepared Part 1 family decoded on this path: the selective partial and discard forms, the planar whole-image `decode_into`, the prepared items and the C ABI decoders, with their public items kept; the bounded sYCC rendered partial renders a window of this path's decode; windowed synthesis applies while window storage is at most half of the plane, or twice the plane up to 512 Ki samples |
| P4.9 (route consolidation) | Requests bounded by the window they decode, with a window's bands held in place of a large tile-component's whole plane, so that windows, reductions and prepared requests on images with components above 64 Mi samples decode on this path within the retired prepared family's bounds |
| P5.3 (route consolidation) | The owned-baseline route decoded on this path: one needed tile's samples become the output planes without a copy, each component's coefficients are released once its samples are packed, the last component first, large components hold bands where that is smaller for all of them together, whole 5-3 synthesis is unchecked where magnitudes prove it safe, and spare threads share the reversible component transform and the packing of each reversible component |
| P6.3 (route consolidation) | The HT routes R7, R8 and R14 decoded on this path: cleanup-only HT sets converted straight to their final form, and unsynthesised reversible components packed as their code-blocks are placed |
| P6.4 (route consolidation) | The native HT decoders of `emuella-j2k-codestream`, `emuella-j2k-ht` and `emuella-j2k-core` deleted, with the uncalled OpenJPH-derived items; the HT set decoder and its native cleanup kernel unchanged |
| P7.2 (route consolidation) | The HTJ2K workload profile, Python's `workload_profile`, traced by the HT set decoder's project-authored cleanup pass, and the native cleanup pass that traced it deleted; its answers unchanged, refusals included, on every HT fixture and on every single-byte change and truncation of each; `decode_htj2k_with_workspace` inspects its input once |

These stages are the component path. Rendered output, including JP2 and JPH
presentation of HTJ2K codestreams, comes from the
[general presentation](jp2-presentation.md#general-presentation), which
presents the components this path decodes, for a whole image and for
[a part of one](jp2-presentation.md#parts-of-an-image).

## Testing

Tests use a project-authored synthetic encoder, compiled only for tests and the
`test-fixtures` feature, that writes codestreams with every admitted construct:
tile grids at any origin, tile-parts in tile-major or interleaved order with
exact or zero TNsot, packet headers in the bit stream or in PPM or PPT
segments, tile-header COD, COC, QCD, QCC and POC, main- and tile-header COC and
QCC that give each component of a tile its own decomposition levels, code-block
size and style, precincts, wavelet transform and quantisation, Maxshift RGN in
the main header and in tile headers, each progression order, main-header POC
volumes, tile-components and whole tiles with no samples, POC volumes that
schedule no packet in some tile, default and explicit precincts, code-block
contributions split across several quality layers, SOP and EPH, each code-block
style bit, main-header QCC and COC, odd image and tile origins, one-sample rows
and columns at odd coordinates, subsampled components, the reversible and
irreversible transforms with derived and expounded quantisation, both component
transforms, and precision from 1 to 32 bits, with wide samples either
full-range or centred in their range so that a 32-bit component exactly fills
the 30-plane store, and a wide RCT whose chroma sum exceeds 32 bits. The
encoder applies the informative forward procedures of Annex F, F.4, on absolute
coordinates, and the Maxshift encoder of H.2 (pages 156–157) to a fixed,
position-derived set of coefficients. Reversible decodes must equal the
encoder's input exactly, and irreversible decodes, including those through the
irreversible component transform, must stay within one sample value of it up to
28 bits, so no external codec is used as an oracle. From 29 bits the finest
expressible HH step reaches one sample value, and the 9-7 bound is twice that
step, up to 16 sample values at 32 bits, where the steps run from 2 to 8; the
ICT is tested to 28 bits. Refusal tests cover each staged construct, precision
of 33 and 38 bits, a sub-band one bit-plane past the store, malformed RGN
placement and values, a component transform over mixed wavelets, and RPCL and
PCRL over separations that are not powers of two next to CPRL over the same
components; and truncation, tile-part order, TNsot and damage tests confirm the
path fails closed.

In HT mode the same encoder writes an HTJ2K codestream: Rsiz and a CAP marker
declare Part 15 with the HTONLY set and the region-of-interest, heterogeneous
and irreversible capabilities its constructs use (A.2 and A.3, PDF pages
35–37), the coding styles select HT code-blocks, and each code-block is coded
as one cleanup pass by the crate's existing cleanup encoder
(`emuella_j2k_ht::encode_ht_cleanup_block`), which is derived in part from
OpenJPH, is listed in `THIRD_PARTY.md`, and serves here only to build test
fixtures. The SigProp and MagRef test encoder in the HT crate's `code_block.rs`
is project-authored. Each HT codestream must decode to exactly what the classic
encoding of the same coefficients decodes to, and so reconstructs the encoder's
original samples exactly only when the transform is reversible and within the
tolerance above for the 9-7 transform, across every progression order, both
transforms and component transforms, explicit precincts, Maxshift regions,
subsampled components at odd origins, tile grids with interleaved tile-parts,
PPM, PPT, tile-header COD and RGN, SOP, EPH, TLM and PLM, a 32-bit component
that fills the 30-plane store, and layer, resolution and component selection.
Mixed codestreams alternate classic and HT code-blocks, including ones that
open with zero-length contributions, and must reconstruct the encoder's
original samples in the same way, exactly only when reversible, under every
progression order and layer limit ([HTMIX decoding](htmix-decoding.md)).
Refusal tests cover styles a population does not permit, reserved style bits in
mixed tile-components, CAP markers that also declare Part 2 without a use of
it, HT or mixed style bits in a Part 1 codestream, sub-bands beyond the store, and damaged HT
segments, including a MagSgn prefix that ends in `0xFF`. Core tests check that
every input of the retired native HT routes keeps its output on this path and
that the neighbours those routes declined either decode through this path,
agreeing with their descriptions, or still fail closed. A codestream unit test
checks that code-blocks packed as they are placed give the samples that
packing the synthesised plane gives.

Further tests cover components of mixed precision and signedness through the
public decode API, POC volumes that earlier volumes have fully scheduled, PPT
segments in a tile's first tile-part ahead of the packets they describe, PLM,
PLT and TLM over interleaved tile-parts of a tile grid with a damaged length
refused, a PPM segment that ends after a zero Nppm in a middle tile-part,
tile-components with no samples at separation 3 through LRCP, RLCP and CPRL,
and decodes of each prefix of the quality layers for 9-7, the ICT and
Maxshift regions, whose samples stay in range and whose error falls as layers
are added. A tile-part shortened together with its Psot is refused, every
byte of three small codestreams is damaged in turn without a panic, and a
decode that then succeeds keeps the codestream's geometry. A test checks the
one-pass per-tile resolution against the per-component A.6 search, and the
`general_part1_decode` fuzz target drives admission and decode with
arbitrary input, and decodes Part 2 codestreams through the facade. Core
tests count admissions to confirm that decode and `decode_shape` admit a
codestream once. They check that a selected image-domain component equals
the same component of a full decode. Caller-owned planar component output
accepts different sample formats when each plane matches its descriptor.
A mismatched plane fails before any sample is written.

Threading tests decode, at 1, 2, 3, 4, 5, 8 and 64 threads, single tiles
and tile grids with classic and HT code-blocks, both wavelets, samples
above 16 bits, a component transform, reductions and a region, with test-only
grain that shares the smallest tile's code-blocks and levels. Every decode
must equal the serial decode bit for bit, decode the same code-blocks and
never run more threads than its limit, and a test-only counter confirms that
each single-tile case shared code-blocks and, without a region, synthesis
levels. Damaged tile data must fail with the serial error, or decode to the
serial output, at every thread count, and helper threads the operating
system refuses must leave the output unchanged. A 512 by 512 single tile
decoded on three threads at the built-in grain, eight code-blocks per thread
and 65,536 samples per level, must share both its code-blocks and its levels
and equal the serial decode. Direct tests compare shared
5-3 and 9-7 levels with the plane forms at built-in and test-only grain, both
origin parities and padded strides, including overflow and non-finite
refusals. The transform crate compares whole-plane output with the line
forms on both sides of the 32,768-row switch. Shared synthesis tests cover
the strip width and padding bounds, including short tails. The
[allocation refusal tests](../crates/emuella-j2k-test-support/tests/failed_allocations/lines.rs)
check recovery with the same workspace after each required line fails and
exact output after optional strip growth fails. `SourceDecoder` must report
the same work for every request on one thread and on three.

Thread-budget tests require the default budget to be rayon's current pool
size, capped at the built-in cap, in a build with the `parallel` feature and
one otherwise, and a budget set with `with_max_threads`, one included, or
written to the field as another value to be honoured exactly. General
requests through `decode_partial` and `SourceDecoder` must decode under the
budget their limits give and equal the serial image. In rayon pools of one,
two and four threads, a tiled image decoded at the default budget and at set
budgets must equal the serial image and be read by no more threads than its
budget, the calling thread alone at a budget of one; the `native-parallel`
gate runs these tests with the `parallel` feature.

Caller-owned output tests write the threading images, a 12-bit component
transform and subsampled components at odd origins across a tile grid, whole,
reduced and as regions, with reordered and repeated components, into planar
and interleaved rows padded past each row, at 1, 3 and 8 threads. Every
written row must equal the owned decode's, no byte between rows may change,
and the reported work must equal the owned decode's work. A target whose
description, plane count, dimensions, stride or length does not hold the
output must be reported before any code-block is decoded, with nothing
written; a set stop flag, and damaged tile data that fails the owned decode,
must leave every byte of the target unchanged, the damage giving the owned
decode's error at every thread count. Core tests repeat the comparison
through `decode_into`, `decode_partial_into` and `SourceDecoder`, with a
test-only counter confirming that each request was written directly, and
check that damaged inputs give each entry point its owned decode's error
without writing.

Region tests decode, at every reduction, the corners, single rows and
columns, the whole image and a deterministic spread of regions across tile
grids at odd image and tile origins, one-column tiles with tile-components
that hold no samples, subsampled components at separations up to 3 with
explicit precincts, both wavelets, both component transforms, quality-layer
limits, reordered and repeated component selections, the codestream domain
and reversible components above 16 bits. Each region must equal the matching
crop of the image-area decode of the same request, and a region whose
projection holds no sample of a selected component must be refused. Test-only
counters confirm that a region inside one tile reads one tile and fewer than
an eighth of the code-blocks. Windowed-synthesis tests decode the same spread
of regions at every reduction on a single tile of odd size, a tile grid
whose tile-components start at multiples of 8, a grid at an odd image origin
whose first tile synthesises whole, subsampled components at separations up
to 3, and both component domains under a component transform, each with both
wavelets and with classic and HT code-blocks. Every region equals the crop
of the image-area decode, and a test-only counter confirms that each case
synthesises some tile-component windowed, and that whole-image and
whole-tile requests, odd origins, reversible components above 16 bits and
`f64` tiles synthesise none. Another test checks that a region near the
whole tile-component, whose window storage exceeds twice its plane,
synthesises whole while a small region synthesises windowed, and in tests
every windowed synthesis asserts that the storage it held stays within the
estimate it was admitted by when it started from no storage, and that the
storage it keeps for the next window of its sample type stays within the
estimate of the largest window synthesised with it. A bounds test synthesises whole planes in
several sign patterns at the largest coefficient magnitudes that the
overflow and finiteness bounds admit, without refusal. The windowed-synthesis
cases assert at each reduction that some tile-component synthesises windowed
below the lowest resolution, and none at it. Every window plan asserts in
tests that the code-block selection's needed band intervals lie inside the
plan's required sub-band regions. A code-block test decodes three small
regions of a 256 by 256 tile with five levels and 8 by 8 code-blocks, with
both wavelets and classic and HT code-blocks: each synthesises windowed,
decodes fewer than a sixteenth of the tile's 1024 code-blocks, and equals
the crop of the image-area decode. Core tests check that region, tile,
layer-limited and reduced requests agree across `decode_partial`, its target
and component information, `decode_partial_into` and the work plan, that a
tile equals the region of its part of the image, and that requests the
domain adapter serves keep their route. A core test checks that a
region or tile away from a tile coded at fewer levels decodes at a deeper
reduction through every partial entry point and `SourceDecoder`, and equals
the crop at that reduction of the same image coded at the deeper levels in
every tile, while the whole image and regions that reach the shallow tile
are still refused. A battery of single- and
multi-tile, subsampled, 9/7, MCT and JP2-wrapped inputs checks that the
target description and the work plan succeed exactly when the decode does
and match its output, component descriptors included, and the codestream
tests check that the general work plan names exactly the tiles each decode
reads. An HT battery does the same for the HT reduced targets and the HT
domain adapter, requiring each to serve at least one
request. Further tests compare
multi-tile, multi-component layer limits with a codestream truncated to its
first layer, cull extreme 16-bit reversible components without overflow,
confirm that a damaged packet in an unselected tile is never read while a
whole-image request fails closed, and reach the selective discard route's
geometry check through a test-only seam.

Corpus evidence for the envelope comes from the Part 1 J2K records of the
ISO/IEC 15444-4:2024 conformance suite (see
[testing](testing.md#part-1-j2k-class-results)). Those codestreams carry at
most 12-bit components, so the 17- to 32-bit range rests on the
project-authored tests above, and none uses RPCL or PCRL over a sampling
separation that is not a power of two. A project-authored codestream of 64
components in 65,535 one-sample tiles, 4,194,240 tile-components and just
inside the admission bound, decodes through the general path in about 3.3 s
with a peak resident set of about 54 MiB in a release build; with 65
components the same layout is refused in about 0.1 s, before any tile is
resolved. The ignored `tile_component_bound_measurement` test reproduces
that measurement:
`cargo test --release -p emuella-j2k-codestream --features test-fixtures --lib tile_component_bound_measurement -- --ignored --nocapture`.

## References

ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: Annex A, A.4.2, A.6.1–A.6.6,
including A.6.3 (pages 51–52), A.7.4, A.7.5 and A.8 (PDF pages 39–61);
Annex B, B.2, B.3 and B.6–B.12, including equations B-12 and B-16 and
B.12.1.3–B.12.1.5 (pages 79–100); Annex E, E.1 (pages 129–131); Annex F, F.3
(pages 132–143) and the informative F.4 (pages 143–153) used by the test
encoder; Annex G, G.1.2, G.2 and G.3 (pages 153–155); Annex H, H.1 and the
informative H.2 (pages 156–157).

ISO/IEC 15444-15:2019, retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`: clause 7, 7.1–7.6 (PDF pages
13–31); clause 8, 8.2 (page 31); Annex A, A.2–A.4, including Tables A.2 and
A.3 (pages 35–37); Annex B, B.3 (pages 40–41).
