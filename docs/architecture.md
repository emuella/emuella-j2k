# Architecture

The workspace separates public policy from codec mechanisms:

```text
emuella-j2k-capi
  └── emuella-j2k
        └── emuella-j2k-core
              ├── emuella-j2k-container
              ├── emuella-j2k-icc
              └── emuella-j2k-codestream
                    ├── emuella-j2k-tier1
                    ├── emuella-j2k-ht
                    └── emuella-j2k-transform
                          └── emuella-j2k-accel
```

`emuella-j2k` is the application-facing public facade. It re-exports an
explicit list of the API implemented by `emuella-j2k-core`, and none of the
lower-level crates' modules, diagnostics or test fixtures. The core crate owns caller-visible images,
parameters, errors, support classification, and high-level
inspect/decode/encode entry points. Lower-level crates parse boxes and markers,
walk packets, decode or encode code blocks, and apply transforms. Optional
parallel and SIMD paths retain deterministic scalar fallbacks.

Among the library crates, project-authored unsafe code is confined to two; the
others keep `unsafe_code = "deny"`. So does the CLI, except in its `signals`
module, which has the C library note a signal to stop. The only other exception
is test-only: the diagnostic allocation-meter examples in
`emuella-j2k-test-support` wrap the system allocator, and they are never linked
into codec libraries. `emuella-j2k-accel` is the internal acceleration boundary.
It holds raw-pointer output views that parallel workers split by consuming
ownership, with manual `Send` implementations for those views. It also holds
pointer-based scalar kernels and SIMD intrinsic kernels selected by runtime CPU
detection. Callers reach them only through checked safe wrappers that validate
geometry and source bounds first. The C API unsafe inventory and its audit do
not cover this crate.

The container crate's `mj2` module reads the structure of
[Motion JPEG 2000](motion-jpeg-2000.md) files over a borrowed byte slice: the
tracks, their timing, and where each frame's codestreams are. It shares the
JP2 Header box reader with JP2 and JPH files and decodes nothing. The core
crate's `mj2` module decodes the pictures: it hands each codestream, with the
JP2 Header box of its sample entry, to the functions that decode JP2 files, and
puts the lines of two fields together. `Mj2Writer`, in the same module, writes
these files. It appends each frame to the caller's buffer and keeps only where
the frame went, and the [movie box comes
last](motion-jpeg-2000.md#where-the-movie-box-goes). The JP2 file writer makes
and checks the JP2 Header box.

The container crate's `jpx` module reads the structure of [JPX files](jpx.md):
their codestreams, headers, defaults, reader requirements and metadata. Its
`extensions` module reads the boxes whose headers repeat, and works out which
repetition a codestream or a layer is of when it is asked for. The core
crate maps its errors, and the facade offers it as `read_jpx` and
`read_jpx_codestream`. The entry points for raw codestreams decode what these
give. One function in the module refuses the codestreams of files that break a
rule of the text. The core crate's `jpx::layer` module renders one compositing
layer, as `decode_jpx_layer`: it decodes the components that the layer uses
through the same entry points, and puts them on the layer's grid. `channels` says
what each channel is for and what number each sample stands for, and `colour`
converts the numbers with the functions that render JP2 files. The
`jpx::composition` module executes the instructions of a Composition box, as
`compose_jpx`: it has each layer rendered as it is needed, draws it on the
picture, and tells the renderer how much work the picture may still take. For
`compose_jpx_thread` it goes on, stage by stage, with the instructions of layer
extensions. `write_jpx` is the other way round: the container crate's
`jpx::write` module writes the boxes of a description, and the core crate's
completes the headers from the codestreams, checks each layer, finds the reader
requirements, and has the file read again before it returns it.

The experimental [`emuella-j2k-capi`](c-abi-safety-contract.md) adapter sits
above the safe public facade in a separate crate. It contains the
foreign-language unsafe boundary. Over positioned raw codestreams it offers
Part 1 inspection and selected one- to four-component region decode, and,
through a separate general decoder handle over the facade's `SourceDecoder`,
whole-image and partial decode of the Part 1 and HTJ2K codestreams that the
general Part 1 path admits. A container decoder handle reads a JP2 or JPH file
into memory within a size ceiling and calls the facade's in-memory inspection,
component-mode and rendered decode operations on it, or keeps the source and
reads the file on demand through the facade's `SourceFileDecoder`. Another handle
holds a file's metadata boxes, and one more asks a decode or an encode to stop. For
[encoding](c-abi-safety-contract.md#encoding) it borrows the caller's planes and
descriptions for the length of a call, gives them to the general encoder or the
file writer, and keeps the bytes for the caller to copy or have written. The
facade owns source parsing, admission, metadata and source-error provenance; the adapter
owns only C representation, handle lifetimes, panic containment and failure
translation.

The dependency-free [`emuella-j2k-icc`](../crates/emuella-j2k-icc/README.md)
crate parses ICC profiles within stated bounds and converts device values
through their grey, matrix or lookup-table transforms to sRGB, linear sRGB or
D50 XYZ, under each rendering intent. The core crate uses it for the profiles
that Part 1 does not admit, when a caller asks for
[any ICC profile](jp2-presentation.md#any-icc-profile). Core's private
`restricted_icc` module still renders the profiles that JP2 allows, with the
same power and sRGB encoding functions.

The dependency-free [`emuella-jpip`](../crates/emuella-jpip/README.md) crate owns
the protocol of [JPIP](jpip.md): messages, requests, sessions and cache models.
It has no transport and does not read codestreams.
Core's `data_bins` module finds the [data-bins](jpip.md#the-data-bins) of a
codestream and of the file around it, and knows nothing of the protocol. The
packets come from the codestream crate's `packet_index`, which makes the walk of
the general decoder and keeps the place of each packet instead of its contents.
The way back, [reconstruction](jpip.md#reconstruction), makes the same walk over
the data-bins that a client holds and writes a codestream that the decoder reads.
Neither package depends on the other, but for a test.
[`emuella-jpip-http`](../crates/emuella-jpip-http/README.md) joins them, through the
facade: it has a [server](jpip.md#the-server) and a [client](jpip.md#the-client)
over HTTP/1.1 on the standard library alone, and is the only library here that
opens sockets or starts threads that outlive a call. The CLI has both as commands,
and adds only the choice of files, the window and the way to stop. The Python binding
has both as classes, and adds the window of a decode, the way to wait without the
interpreter's lock and the end of a server with the interpreter.

Classic block coding in `emuella-j2k-tier1` uses a project-authored Annex C MQ
coder and Annex D coefficient-context model. Its standards basis, design
boundary, and qualification record are documented in
[`tier1-implementation.md`](tier1-implementation.md).

The CLI, Python and WebAssembly crates are adapters; they must not become alternate codec
implementations. The [Python binding](python-binding.md) calls the facade's
inspection, component-mode and rendered decode, positioned-source decode,
metadata reading, general encode and file writing operations and owns only
request translation, reads from Python file objects, array conversion and typed
exceptions. Its conversion of colours calls `emuella-j2k-icc` in the same way, and
its JPIP client and server `emuella-jpip-http`. The
[WebAssembly package](wasm.md) calls its inspection, decode,
general encode and file writing operations and owns option objects, typed
arrays, canvas pixels, typed errors and the refusal of further calls after a
trap. The
test-support crate creates deterministic inputs through project-owned
algorithms. External reference codecs and corpora are never runtime
dependencies.

The [general encoder](general-encode.md), `general_encode` in
`emuella-j2k-codestream`, writes raw codestreams of any structure that it
documents, from a description of the image and its coding. It counts the
working storage it reserves against a limit of the caller's, and its scoped
threads never change its output. Core maps its errors and builds its components
from an `ImageView`; its types are the codestream crate's, re-exported. The
bounded encoders keep their own code and output, and share with it only the
transform and code-block crates.

The [independent U8 native-plane contract](native-planes.md) selects a bounded
subset of existing Part 1 component decode for atomic full-image publication.
Core uses a crate-private predicate to keep those caller requests on the owned
staging adapter, avoiding partial publication by parallel component jobs.
Codestream admission, prepared/partial execution and encoder APIs are unchanged.
The independently authored native fixture builder belongs to test support and
is reusable by JP2 presentation tests without assigning display roles to native
planes.

## Part 15 signalling and admission

The [irreversible HT foundation](ht-lossy-foundations.md) shares the established
analysis, HT cleanup, packet writing and irreversible reconstruction machinery.
Its outputs decode on the general Part 1 path, as every HTJ2K codestream
does. The additive
`Htj2kLossyEncodeOptions`, `encode_htj2k_lossy` and `encode_htj2k_lossy_jph`
expose that same selected profile through checked `ImageView` adapters. The
codestream owner supplies the shared format, geometry and rate preflight
before core converts interleaved RGB to planar storage. Greyscale and planar
input borrow their original rows; RGB conversion reserves each plane fallibly.
Checked final-row extents allow padding without requiring padding after the
last active byte. All plane metadata must agree with `ImageInfo`.

The [public lossy contract](ht-lossy-public-api.md) records the fixed two-level,
no-MCT, single-tile/layer profile, rate tolerance and resource envelope. Its
JPH writer reserves the complete output fallibly, calls the raw encoder once
and wraps its bytes with the existing container writer. The native full-image
and partial routes that once decoded these outputs, R7 and R14, are retired
([retired bounded routes](decoding-profiles.md#retired-bounded-routes)); the
general Part 1 path serves every request they served, with the same answers.

The lossy HT spatial preparer, its region workspace and the prepared route
that described and decoded those partial requests were removed in
`d5be1ccf197f157e56126f472961ef10a394c2e4` (emuella-j2k#257), with the native
HT decoders. `Part1DecodeWorkspace` keeps
`set_lossy_ht_spatial_region_memory_limit` and its accessor for
compatibility; the value bounds nothing. The
[calibration record](lossy-ht-spatial-region-calibration.md) is historical.

The [HTMIX decoding decision](htmix-decoding.md) records how the general
Part 1 path admits each code-block population and discovers each mixed
code-block's method from its packet contributions. It supersedes the
[HTMIX disposition](htmix-disposition.md), which records the boundary of the
retired native routes.

The codestream parser retains SIZ, CAP, PRF and CPF as separate structural
state. CPF identifies the profile of the corresponding Part 1 codestream used
for reversible transcoding; it is not required to equal the profile field of
the current HTJ2K codestream. Part 15 kind identification requires the mapped
Rsiz and Pcap declaration, while the admission predicates kept from retired
routes are later, narrower decisions.

Packet-level SINGLEHT checking is bounded: the validator skips every CAP
`Mixed` declaration, even when effective COD/COC is homogeneous HT (`0x40`).
It does not establish SINGLEHT contradictions for those declarations.
For admitted homogeneous grammar, placeholder passes before the
first non-empty cleanup are not HT sets; once that first set has appeared, a
later empty or non-empty set contradicts SINGLEHT. After that first set, each
set's Cleanup and refinement segments carry their own length fields, so a
later empty set's refinement length is read and must be 0. A later packet
contribution may reach its final set through an empty bridge: the reader
reads one length field per bridge segment, completes the preceding set's
`Z_blk` and retains only the final set. A SINGLEHT contradiction and B.3
violations in the bridge remain validity errors. Well-formed bytes before the
final set would need more than one retained set from one contribution, which
the reader does not yet split (issue #157), so it rejects them as
unsupported. The shared packet walker reads mixed tile-components for the
general Part 1 path, which distinguishes each mixed code-block from a classic
Part 1 code-block first.

The admission predicates kept from the retired native HTONLY routes are
deliberately later than both stages above. They use effective main-header
COD/COC state and parsed packet contributions, rather than treating every
`Ccap^15` permission bit as proof that its mechanism occurs, so
declaration-only permission for multiple HT sets, ROI, heterogeneous state or
irreversible coding does not by itself change their answer. They select no
decoder: every request decodes on the general Part 1 path or its domain
adapter. The full-image lossless and irreversible predicates decide which
requests `decode_htj2k_with_workspace` declines with `Ok(None)`, and the
lossless one keeps the whole-image bound of a single tile of that profile
([general path limits](general-part1-decode.md#limits)). The native-grid,
reduced and high-component predicates, and the ROI and tile-progression
inspection envelopes, below have their own bounded effective-state and request
contracts; their envelopes are not interchangeable, and a request that one of
those predicates admits goes to the domain adapter. HTMIX and HT-declared
population modes and a cleanup magnitude bound above 18 fail each of these
predicates. A later zero-byte Cleanup-set announcement counts as an actual
second set once the first non-empty set has appeared; leading zero-byte
placeholders do not. Admission walks the complete packet source but retains
only the first and latest set once this unsupported multiplicity is known.
Packet contradictions are still validity errors before unsupported-mechanism
admission.

Inspection validates the packet signalling of two bounded HT envelopes whose
own window route has been retired: the three-level, three-component, ROI-free
reversible tile-progression envelope, with two tile-zero LRCP POC volumes and
inherited RLCP elsewhere, and the one-component, one-level Maxshift ROI
envelope, whose tile-zero Maxshift resolves main QCC over QCD. Resource
preflight precedes packet work, and small tile-local header scopes keep the
effective POC resolver from rescanning the global marker list. Every packet of
every tile is walked, retaining only the first and latest HT set, so SINGLEHT
contradictions are reported as invalid. The general Part 1 path decodes their
windows ([HT ROI and tile-progression windows](decoding-profiles.md#ht-roi-and-tile-progression-windows)).

The native partial API keeps the admission predicate of a retired HT-owned
reduction-two transformed-component branch. After the same structural and
effective-mechanism stages, it admits a raw, origin-aligned single tile with
one-layer LRCP packets, five decomposition levels and three matching unsigned
8-bit, unit-sampled components with MCT, 5/3 and the established
no-quantisation QCD contract. A request must select component 0, discard
exactly two levels and use planar output without a region, tile or layer
limit. Packet walking reuses the existing single-effective-precinct
inline-header route, including signalled SOP and EPH; packed headers remain
excluded, and every packet is parsed before the request is admitted. Before
packet-state construction, checked reduced geometry is limited to 16 Mi
component samples, matching the native profile component bound.

A request the predicate admits goes to the domain adapter, which plans it on
the general Part 1 path with `before_component_transform` set: the general
path reconstructs component zero at the reduced geometry and publishes it
before the inverse colour transformation, in either requested component
domain, as the retired branch did. Its route is
`general-part1-domain-adapter`. The predicate refuses the irreversible 9/7
shape with an `Unsupported` wavelet transform, so that the general path serves
it in the requested domain; the retired irreversible branch returned the same
output. Full-image support classification and ordinary full HT decode are
unchanged.

This boundary follows ISO/IEC 15444-15:2019, clauses 6.1 and 8.3, normative
Annex A, A.1–A.4, and Annex B, B.3, PDF pages 10, 31 and 35–41, at retrieval
revision `10baf9472429d52f5d6b5f9b7a892dbed395b1db`, together with the effective
COD/COC precedence in ISO/IEC 15444-1:2024, Annex A, A.6.1 and Table A.15, PDF
pages 46–48, at retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. The admission logic and synthetic
tests are project-authored and reproduce no protected standards text or
payload.

## Native HTONLY component grids

### High-component native output

The independently granted HT high-component permission checks the
[decoder contract's](decoding-profiles.md#high-component-native-output)
component, geometry, coding and header envelope before packet topology. Its
structural envelope allows up to two layers so SINGLEHT contradictions can be
reported before the one-layer native decline. It resolves the two complete
adjacent RLCP/CPRL volumes, every effective COD/COC and QCD/QCC, and one main
RGN with normal one/two-byte selectors. No Part 1 permission is granted and no
functional tile override is admitted. Marker scanning is linear; component
lookups are bounded by 257, geometry by 64×64 and packet scheduling by 1,028
packets before the native one-layer limit reduces that to 514.

The ROI's extended quantiser width applies to its unselected component during
packet validation. This permission retains header magnitude metadata beyond
the classic coefficient-store limit, so every legal shift through 37 remains
structurally checkable. Native shift and coefficient-width limits still apply
afterwards; other packet permissions keep their existing bounds.
All packet headers, lengths, magnitude declarations and
HT-set signalling are validated before the request is admitted. This
admission predicate is all that remains of the retired high-component route.
A full planar component-zero request that it admits goes to the domain
adapter, route `general-part1-domain-adapter`, which decodes it on the general
Part 1 path with `before_component_transform` set: the general path returns
component zero before the inverse RCT, with the samples, `ImageInfo` and shape
that the retired route returned, and publishes to caller storage only after
the decode succeeds. `decode_component_info` keeps the retired route's
refusal for this shape, and general all-component inspection remains
unsupported for it.

This follows Part 1:2024 A.6.1–A.6.6 and B.12 (physical pages 46, 49–55,
96 and 98–99), retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`;
Part 15:2019 A.5 (page 38), retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`; and Part 4:2024 B.2.3/B.2.5
(pages 25–26), retrieval `725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`.
The code and synthetic fixtures are project-authored; no external payload,
pixels or standards expression enters the public tree.

### Six-level irreversible reduced component

The reduction-three admission predicate of a retired branch owns its admission
independently of the Part 1 selective profiles and the five-level HT
predicate. It requires one zero-origin tile/part, three matching unsigned 8-bit
unit-sampled components, MCT, six 9/7 levels, twenty RLCP layers, 64×64 HTONLY
blocks, and explicit 128×128 precincts at all resolutions. Only main-header
scalar-expounded QCD and optional QCC are admitted; quantisation resolves for
every component, including unselected components. COC, tile overrides, ROI,
progression changes, packet markers/relocation and registration remain
excluded.

An HT-owned packet permission is independently rechecked by the shared walker;
it grants no classic Part 1 permission and does not broaden full-image HT
support. The classic P0.04 shape has its own admission predicate, whose
requests the domain adapter also serves
([general Part 1 component decode](decoding-profiles.md#general-part-1-component-decode)).
All packets are validated, with at most the first and latest HT sets retained
during admission; actual multiple sets remain unsupported. The full reference
plane is limited to 16 Mi samples before packet topology; the existing
packet-count and precinct-state limits also apply. A request the predicate
admits goes to the domain adapter: the general Part 1 path reconstructs
component zero through resolution three with `before_component_transform` set,
so no inverse ICT is performed, in either requested component domain.

The changed packet and quantisation envelope follows ISO/IEC 15444-1:2024,
A.6.1/A.6.4/A.6.5 and B.12.1.2 (physical pages 46–47, 52–53 and 96), at
retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`. Matching-grid ICT
conditions are in G.3 (pages 154–155). Transformed component-zero qualification
is distinct from display RGB, following ISO/IEC 15444-4:2024 B.2.3.1.2 and
B.2.5 (pages 25–26), retrieval
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`. All implementation and synthetic
fixtures are project-authored; no protected payload or pixels are embedded.

### Retired reduced component envelopes

Inspection validates the packet signalling of two further bounded HT
envelopes whose reduced component branches have been retired. The
reduction-five envelope admits three unit-sampled 8–16-bit components with
independently signed or unsigned formats, one zero-origin tile/part, no MCT,
reversible 5/3, six levels for component zero and six through eight for the
others, CPRL with one through thirty layers, 32/64-sample code-block axes,
explicit square 128/256 precincts and optional inline SOP/EPH. The sampled
reduction-three envelope admits four unsigned 8-bit components sampled
1×1/1×1/2×2/2×2, with effective decomposition counts 6/3/6/6, transforms 9/7,
9/7, 9/7 and 5/3, no MCT, one through seven PCRL layers, 32×32 blocks and
explicit square 128/256 precincts. Each grants its own HT-owned multi-precinct
packet traversal to the shared walker, without granting any classic Profile-0
permission, and inspection walks every packet. The general Part 1 path decodes
their reduced component-zero requests and returns the samples, `ImageInfo` and
component descriptors the retired branches returned
([retired bounded routes](decoding-profiles.md#retired-bounded-routes)).

These envelopes follow ISO/IEC 15444-1:2024 A.6.1/A.6.2, A.6.4/A.6.5,
B.12.1.4, B.12.1.5 and E.1.1 (physical pages 46, 49–54, 97–98 and 129–130),
retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`. Part 4:2024
B.2.3/B.2.5 (pages 25–26), retrieval
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`, separates native reconstruction
from Class-0 signed arithmetic scaling. All implementation and synthetic
evidence is project-authored; no standards expression, protected payload or
decoded pixels enter public artefacts.

### Heterogeneous reduced ROI component

The independent sampled-RPCL HT permission of the retired `ht-reduced-roi`
branch resolves the four native sampling grids and main coding/quantisation
overrides of the locked P0.06 shape described in the
[decoder contract](decoding-profiles.md#heterogeneous-reduced-roi-component). A
linear marker scan admits one main and one tile component-zero RGN; the tile
assignment overrides the main without applying both shifts. No Part 1 profile
permission is granted. Inspection and Part 15 packet signalling validation
walk every component and packet of the envelope with this permission, so a
SINGLEHT contradiction in its packets is invalid. The general Part 1 path
decodes its requests: it restores ROI coefficients by the effective Maxshift
and reconstructs them with the reconstruction parameter one half, where the
retired branch used zero
([retired bounded routes](decoding-profiles.md#retired-bounded-routes)).

The basis is Part 1:2024 A.6.3–A.6.5, B.12.1.3, E.1 and H.1 (physical
pages 51–54, 97, 129–130 and 156), retrieval
`34e5d1639b9f121807e620c001893ca9d2c8f977`, and Part 15:2019 A.5 (page 38),
retrieval `10baf9472429d52f5d6b5f9b7a892dbed395b1db`. Public code and synthetic
fixtures are project-authored without protected payloads or standards expression.

### Full native grids

The retired full native component-grid route keeps its prepared admission
plan. It requires one unsigned 8-bit non-unit-sampled component, one tile and tile-part,
three effective reversible 5/3 levels, one through six LRCP layers, one
effective precinct per resolution and inline headers (including SOP/EPH).
Main COD/COC and QCD/QCC resolve before block dimensions, transform and
coefficient-transfer guard bits are selected. Unused irreversible defaults do
not change an effective reversible component into an irreversible one.

Absolute SIZ endpoints determine the native plane. The 16 Mi-sample bound is
checked before packet-state construction. The plan admits component origins
aligned to eight samples, including non-zero and odd reference-image origins;
other phases fail closed.

The decode that reconstructed these planes is retired, and the general Part 1
path decodes what the plan admits. The public
request is still limited to raw codestreams, component mode and planar all-
or component-zero selection, and other requests of an admitted shape keep
their refusals. For the one-component shape the codestream and image domains
coincide, so the general path serves the request directly, as route
`general-part1`, with the reference-image `ImageInfo`/`decode_shape` and the
native `ComponentInfo` that the retired route returned. The existing
unit-sampled lossless and reduced classifiers retain their boundaries.

A second shape uses this prepared grid mechanism for three matching unsigned
8-bit sampled components with reversible MCT and one to 64 tiles. It admits
exactly one complete part per tile, the same homogeneous three-level coding
style and effective reversible quantisation, and one native precinct per
component/resolution/tile. Every absolute tile-component origin must align to
eight samples; image-edge clipping may produce smaller final tiles. Aggregate
native component samples are bounded to 16 Mi before packet preparation.
The other components' packet grammar is validated during admission.

This shape requires explicit planar component-zero selection. A request that
it admits goes to the domain adapter, route `general-part1-domain-adapter`,
which returns the transformed codestream component before inverse RCT from
the general Part 1 path, as the retired route did. It does not decode display
RGB and then attempt to recover luminance after clipping. All-component
output, other selectors, rendered resampling, JPH, ROI, heterogeneous tile
state, reductions and layer limits remain excluded. The original one-component
shape is still single-tile and permits either all or component-zero selection.
Geometry follows ISO/IEC 15444-1:2024, B.2/B.3 and F.1–F.3 (physical pages
80–82 and 132–133); the matching-grid RCT requirements are in G.2 (page 154),
retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`. The native transformed
component comparison is distinct from full image reconstruction, as described
by ISO/IEC 15444-4:2024, B.2.3.1.2 and B.2.5 (pages 25–26), retrieval
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`.

### Classic reversible-MCT regional output

Historical: this section describes the source-backed prepared engine that
`53314605a6860af0a1493c2be7046ac4b3226539` (emuella-j2k#253) removed.
Positioned sources now decode on the general Part 1 path
([decoder profiles](decoding-profiles.md#classic-part-1-regional-output-with-reversible-mct)).

The source-backed prepared route has a separate reversible-MCT permission
within the existing classic Part 1 EPH envelope. It requires three matching
unsigned 8-bit unit-sampled components, reversible 5/3, default-precinct LRCP
packets and one complete `TPsot=0` part for every SIZ tile. A SOT count of one
and an unspecified `TNsot=0` are equivalent only after the complete indexed
sequence has proved that invariant, bounded every payload, reconciled any TLM
with SOT and `Psot`, and reached terminal EOC. Duplicate, missing, non-dense,
out-of-range, inconsistent and genuinely multi-part sequences remain rejected.

Requested outputs and reconstruction dependencies are distinct in the
prepared plan. Packet-header state is validated for the complete admitted
sequence, while retained packet bodies, code blocks and synthesis windows cover
the common bounded region for components 0–2. Inverse RCT runs only after all
three private component regions are reconstructed. Publication then copies
only the caller-selected component or components; output descriptors preserve
their requested source-component identities. This keeps the existing one-plane
C ABI unchanged and ensures a late dependency or source failure cannot mutate
caller storage. Work and source-read accounting include all transform
dependencies; final output accounting includes only published planes.

Before any dependency work, execution admits the aggregate peak for all three
`i32` reconstruction planes, bounded-window coefficient and transform storage,
scalar full-synthesis scratch, and the requested RGB staging retained across
tiles. The ordinary 640 MiB ceiling applies when the caller supplies no lower
limit. MCT execution reports that aggregate admission and intermediate RGB
bytes; it rejects forced synthesis backends, crossover routes, parallel phase
plans and Tier-1 plans because this transactional branch executes scalar
dependency reconstruction with its preparation-selected regional windows.

The inverse ordering follows ISO/IEC 15444-1:2024, G.2 and G.2.2, PDF page
154, retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`. Tile-part, TLM and
packet structure follow A.4.2, A.7.1, A.7.3 and B.11–B.12, PDF pages 39–40,
56–59 and 95–96 at the same retrieval. This is not general tile-part
continuation or interleaving support.

Leading placeholder-only layered HT contributions consume a complete
zero-length field covering their announced passes before the next block's
header. This repairs packet alignment without treating placeholders as actual
HT sets or relaxing SINGLEHT validity. The geometry and override basis is
ISO/IEC 15444-1:2024, A.6.1/A.6.2, A.6.4/A.6.5, B.2/B.3 and F.1–F.3,
physical pages 46–53, 79–82 and 132–133, retrieval
`34e5d1639b9f121807e620c001893ca9d2c8f977`; the placeholder basis is
ISO/IEC 15444-15:2019, B.1–B.3, physical pages 40–41, retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`.

## Bounded reversible HTJ2K encode and JPH output

`encode_htj2k` writes raw HTJ2K codestreams only. Its
`Htj2kEncodeOptions::decomposition_levels` field admits zero or one: zero keeps
the established cleanup-only byte path, while one applies one reversible 5/3
level before the same repo-owned HT cleanup block boundary. Two or more levels
fail explicitly. The additive `encode_htj2k_jph` entry point accepts the same
options and input matrix. It calls the raw encoder once, then places those exact
bytes in one contiguous codestream box behind deterministic JPH file-type,
image-header and enumerated greyscale or sRGB colour boxes. Container writing
does not introduce a second HT encoding route.

The JPH reader and writer share one bounded Annex D container contract. A JPH
file has exactly one JPEG 2000 signature, followed immediately by exactly one
file-type box, and exactly one `jp2h` after that file type and before the first
`jp2c`. The file-type brand is `jph `, its minor version is zero, and its
compatibility list contains `jph ` membership; repeated compatible-brand
membership is harmless. The inherited `jp2h`
boundary requires `ihdr` first, conditionally admits one `bpcc`, keeps `colr`
boxes contiguous, and validates the cardinality and payload structure of
`pclr`, `cmap`, `cdef` and `res `. Palette and component-mapping dependencies,
component and palette selectors, channel-definition domains, and resolution
children are checked before optional presentation is classified. For
enumerated greyscale, sRGB and sYCC, an explicit channel definition must cover
every channel and required colour; the default ordered colour channels must
omit that box. Unsupported ICC and vendor methods do not acquire an inferred
colour count. When both resolution children occur, capture resolution precedes
default display resolution. JP2 still
requires `colr`; JPH may omit it only for an `ihdr` whose colourspace is
unknown, and such a header cannot describe a type-0 colour channel. The JPH
single-alpha and application-specified channel rules are applied without
changing JP2 rules. At least one `jp2c` is required, every `jp2c` must contain a
structurally parsed HTJ2K codestream with EOC at the end of the box payload,
and the first codestream SIZ dimensions, component count, precision and
signedness must agree with `ihdr` and `bpcc`. Checked box arithmetic, field
domains and exact containing-box bounds precede metadata allocation. Legal
unknown boxes remain byte-preserved.

This JPH validation is container and codestream admission, not presentation or
decode expansion. JPH palette, component mapping, channel definition, alpha, ICC,
unrecognised colour interpretation, multiple-codestream composition, HTMIX and
codec profiles outside the existing decoder remain unsupported. A structurally
valid file can therefore inspect as unsupported; structural contradictions are
rejected first. Caller-owned decode routes inspect and size the complete input
before publication, so invalid JPH input cannot partially change output. The
deterministic writer emits one codestream and preserves the raw
`encode_htj2k` payload byte-for-byte. The additive lossy JPH route uses the
same container contract and preserves `encode_htj2k_lossy` output; it does not
widen optional presentation support.

The one-level matrix is one tile, one layer, LRCP, default precincts, 64 × 64
code-blocks, HT-only cleanup coding, zero origins, no component subsampling and
no multiple-component transform. It accepts greyscale or RGB, planar or
interleaved input, and unsigned `U8` or 16-bit `U16_LE` storage. The RGB route
transforms each native component independently, so component decode returns the
original native red, green and blue samples without an inverse colour
transform. The one-level `U16_LE` route admits the complete unsigned native
range. A reversible 5/3 level can produce 17-bit transformed magnitudes: the
two polarities of the 2 × 2 full-range checkerboard produce HH coefficients of
−131070 and 131070 and signal a QCD exponent of 17.

For one level the encoder measures the largest absolute coefficient of
each band across all components before it writes QCD. It signals one guard
bit and the number of bits needed for that magnitude as the exponent, with
a minimum of one even for an empty or all-zero band. One guard bit makes
that exponent the band's full magnitude capacity in bits. This preserves
the profile's bytes. The [general encoder](general-encode.md#exponents-and-guard-bits)
uses the informative E-10 method instead and normally writes three guard
bits for HT. Both choices permit exact reversible reconstruction under
Part 1 A.6.4 and E.1 (PDF pages 52–53 and 129–130).

Each included block has one HT cleanup pass and no refinement or placeholder
passes. Its packet signals one fewer zero bit-plane than the band's capacity.
Part 15 B.3 (PDF pages 40–41) and 7.6 (PDF pages 30–31) therefore deliver all
the magnitude planes to Part 1, including when the count of zero bit-planes
is zero. CAP separately bounds the HT cleanup magnitudes. For this reversible
profile they must each be strictly below two raised to the signalled bound
(Part 15 8.7.3, Table 4 and A.3.7, PDF pages 32–33 and 37). The encoder
uses the greatest fitted exponent with a minimum bound of eight. The
16-bit checkerboard above therefore has bound 17. A JPH file carries the
same signalling in its contiguous codestream (Part 15 D.3 and D.5, PDF
pages 62–63). The
[reader comparison](general-encode.md#the-older-ht-encoder-without-a-rate-target)
records where FFmpeg has trouble with this profile.

The scalar reader can reconstruct a cleanup-only block directly in the
form required for placement. This needs complete 4 × 2 octets, at most
64 columns and at most 14 skipped bitplanes. It packs the MagSgn prefix
into the worker's existing buffer, accounting for stuffing and one fill
byte. For each pair of rows it first decodes the VLC information, then
updates the south predictors as it writes the signed coefficients. A
fixed 80 KiB table gives the bit positions, masks and implied bits for
each quad. The largest centred magnitude bounds the block before its
output can be accepted. A failed bound or exhausted fill byte discards
the provisional coefficients and leaves the set to the general pass.

With automatic selection, the [x86-64 row kernel](testing.md#kernel-inventory)
takes precedence for 64 columns and even height on a suitable processor.
It covers all supported depths. The MEL and VLC readers decode 32 quads
in order. The kernel combines the flags with the previous row's
predictors to find the field widths. A parallel prefix sum locates
the fields in the packed MagSgn buffer. It reconstructs 16 samples
at a time and retains just the predictor state and peaks needed for
the next pair and the final bounds check. Loads at the end of the
buffer mask off absent bytes. A declined block follows the same
general pass as the scalar path.

The original native kernel traverses complete 4 × 2 octets at every depth. With
15 or more skipped bitplanes it reconstructs each quad in turn. When all
four slots are significant and their bound is at most 14 bits, one read
of at most 56 bits supplies the quad. Its bound and exponent reductions
select the four bit offsets and masks. Sparse or wider quads use the
checked `u32` materialiser, which can read all 18 explicit MagSgn bits
of a 17-bit transformed magnitude including its sign. Shallower blocks
retain the prepared octet and acceleration routes. Blocks with partial
octets use the general quad traversal throughout.

For non-initial pairs where both VLC lookups are certain to proceed,
the native reader can decode two codewords and their UVLC values from
one four-byte window and its buffered bits. A reader reporting progress
retires only the bytes the individual lookups would load, including
their seven-bit lookahead. Direct reconstruction needs only the
coefficients, so it can retain the rest of a checked window for the
next pair and carry its last byte into the next stuffing check.
The general reader handles short tails, possible stuffing and MEL
events, including runs that leave the initial nibble unread. An empty
octet can write zeros without reading magnitude or sign bits.

Very small one-level images represent empty high subbands without
included code blocks. Byte-aligned cleanup termination handles an
empty partial MEL byte explicitly, avoiding a shift by eight on an
eight-bit value.

The marker and transform route follows ISO/IEC 15444-15:2019, clauses
6.1–6.3 and normative Annex A, A.1 and A.4, PDF pages 10–11 and 35–38, and
ISO/IEC 15444-1:2024, Annex A, A.6.1–A.6.2, Annex B, B.5 and B.8, and Annex F,
F.2.2, PDF pages 46–51, 85–86, 88–89 and 132. The Part 15 retrieval revision is
`10baf9472429d52f5d6b5f9b7a892dbed395b1db` (reviewed bundle
`e7d1936131227fae2d3f8315309de4dedc83eb3f`); the Part 1 retrieval revision is
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). Part 15:2019 refers to the 2019
Part 1 edition, whereas the locally reviewed normative core is Part 1:2024.
This bounded profile relies only on the established COD decomposition count,
reversible-transform signalling, resolution/sub-band organisation and
one-layer packet model; it does not rely on a post-2019 Part 1 feature or use
the later edition to reinterpret Part 15.

The JPH container calibration additionally follows ISO/IEC 15444-15:2019,
normative Annex D, PDF pages 62–64, at retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`, together with its mapped inherited
ISO/IEC 15444-1:2024 Annex I structure, PDF pages 160–181, at retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`. The implementation and
synthetic tests are project-authored and reproduce no protected standards
text, table or payload.

The decomposition orchestration, transform use, packet construction, scalar
fallback, termination repair, JPH composition, tests and this description are project-authored
from those standards routes. The closed OpenJPH-derived file set, pinned source
revision, headers, attribution, tables and provenance inputs are unchanged.
The independently designed termination repair is contained in the already
allowlisted cleanup encoder file under the approved repository authority; no
external implementation source, test, constant, table, payload or diagnostic
informed it.

## Common-grid and JP2 default-image geometry

The codestream crate provides semantically neutral SIZ common-grid arithmetic.
It derives one scalar spacing as the greatest common divisor of the combined
set of every non-zero horizontal and vertical component separation, then maps
absolute, non-empty reference-grid bounds through checked ceiling division by
that same spacing on both axes. The plan retains the absolute common-grid
origin, dimensions, spacing and each component's checked native-grid bounds.
It does not assign presentation meaning or resample samples.

The core crate selects that neutral arithmetic as JP2 default-image geometry
only after the container boundary has identified a JP2 input. Raw J2K remains
a codestream reconstruction input and does not acquire JP2 presentation
semantics. JPH and HTJ2K admission are unchanged.

Public native component output remains unchanged. Unequal-grid rendered decode
is limited to sYCC and [colour code points](colour-code-points.md) with chroma,
whose subsampled channels the general presentation holds on the image grid, for a whole image and for a part. Resolution reductions of
`decode_partial` continue to describe native component reconstruction, and
[rendered partial decoding](#rendered-partial-decoding) presents a reduced image;
common-grid and JP2 default-image planning select neither.

The neutral SIZ arithmetic follows the image, component, registration and
reduced-grid navigation in ISO/IEC 15444-1:2024, Annex A, A.5.1 and A.9.1,
and Annex B, B.1–B.5. JP2 default-image selection follows Annex I,
I.5.3.1.1. The reviewed retrieval revision was
`34e5d1639b9f121807e620c001893ca9d2c8f977`. The description and deterministic
tests are project-authored and do not reproduce standards prose, equations or
tables.

## Rendered partial decoding

`decode_rendered_partial`, `decode_rendered_partial_info` and
`decode_rendered_partial_into` take the same `PartialDecodeOptions` as the
native partial API and render a region, a tile, a reduction or the first quality
layers. What they accept and return is described with
[JP2 presentation](jp2-presentation.md#parts-of-an-image). They began as a
bounded profile for one kind of sYCC file, which the design below replaced with
the same output.

The crate-private `general_presentation` module resolves a rendered request in
one place: the colour, palette, channels and any ICC conversion, whether the
whole image or a part is asked for. The whole-image and the partial plan then
differ in the area that they decode and in the bounds that they check, so a part
renders the files that the whole image renders and refuses the rest with the
same errors. Both end in one renderer, which takes, for each component, the
decoded samples that the output's columns and rows show.

A reduction by `d` levels divides the reference grid by `2^d` and leaves every
component's separations as they are (ISO/IEC 15444-1:2024 B.5). The renderer
works on that reduced grid, so sample and hold needs no rule of its own there. A
component sample shown at the edge of a part can lie outside it. The plan widens
the decoded area to such samples, and the renderer leaves the surplus out. The
decode is that of the [general Part 1 path](general-part1-decode.md), which reads
only the tiles and code-blocks that the area needs. Nothing decodes a whole
image to crop it, and caller-owned storage is written only after the part has
been decoded and rendered.

The JP2 clauses and the retrieval revision are those of
[JP2 presentation](jp2-presentation.md). The hold policy and the tests are
project-authored; no ISO expression is reproduced.

## Baseline JP2 header admission

JP2 parsing admits one structural header before the first contiguous
codestream. The image header is first and singular, colour specification boxes
form one non-empty contiguous sequence, and bits-per-component metadata is
present exactly when component precision or signedness varies. Legal field
ranges and component cardinality are checked at the container boundary.

The core then compares image width, height, component count, precision and
signedness with SIZ in the first contiguous codestream. A mismatch is invalid
metadata, not a request to prefer one source, and is rejected before decode can
write caller-owned output. Unknown boxes retain the existing byte-preserving
behaviour unless they interrupt a required sequence.

This admission establishes container and codestream consistency only. It does
not produce presentation pixels or select palette application, component
mapping, channel or alpha interpretation, ICC transforms, colour conversion,
resampling, resolution handling or multiple-codestream composition. The
separate [bounded mapped JP2 profile](jp2-presentation.md) admits palette,
mapping, channel order and straight alpha after this admission, and the
general presentation renders it, staging reconstruction and projection before
caller publication, with a separate expanded-output bound.
Unimplemented presentation metadata is reported by support classification
without making an otherwise well-formed container invalid. Signed resulting
grey/sRGB channels in optional mapping/channel definitions are invalid; the
existing direct/native container-admission contract is unchanged. Component-mode
decode may still expose admitted raw codestream planes and applies no
presentation transform. Component output metadata is inferred from the raw
selection: all one- and three-component outputs are labelled grayscale and RGB
respectively, while other counts and explicit subsets remain unknown. JP2
colour metadata does not alter that inference. The bounded mapped profile and
the separate direct greyscale and sYCC profiles above have their own admission
predicates. Rendered requests outside those profiles fail closed for high-depth
or signed samples, optional presentation, sYCC, ICC, vendor, reserved or
unrecognised colour metadata.
Partial decode requests are native component selections; a request that
the partial routes decline goes to the general Part 1 path in component mode.

The authority is ISO/IEC 15444-1:2024, Annex A, A.5.1, PDF pages 41–44, and
Annex I, I.2.2, I.5.3–I.5.4, PDF pages 160–171 and 181. The reviewed retrieval
revision was `34e5d1639b9f121807e620c001893ca9d2c8f977`.
