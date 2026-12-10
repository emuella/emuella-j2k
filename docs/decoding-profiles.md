# Decoder profile contracts

This document records the exact selected Part 1 and HTJ2K inspection and native
decode requests exposed by the public API. Start with the
[supported-profile overview](supported-profiles.md) to choose an operation;
inspection, packet validity, decode admission and a particular output request
are separate claims. These bounds describe implemented routes, not general
JPEG 2000 or Part 15 conformance. Unless a section says otherwise, nearby
formats, requests and output modes do not inherit its support.

## General Part 1 component decode

Raw J2K codestreams that every profile-scoped route declines may still decode
through the [general Part 1 path](general-part1-decode.md), and so may the
codestreams of JP2 files in component mode. This includes component requests
that the owned baseline profile classifies but whose header checks it
refuses, such as multi-tile 9/7 codestreams. So may raw
HTJ2K codestreams that every native HT route declines when their CAP marker
declares only Part 15. That includes the HTDECLARED and MIXED code-block
populations and styles that let a code-block be classic or HT (HTMIX), whose
code-blocks it discovers one by one (ISO/IEC 15444-15 A.3.2 and A.4, PDF pages
36–38; [HTMIX decoding](htmix-decoding.md)). It currently admits
any tile grid at any image and tile origin, any number of tile-parts per tile,
interleaved between tiles, 1–32-bit signed or unsigned components, which may
differ in precision and signedness, at any sampling separation, reversible
5/3 or irreversible 9/7 at any decomposition count, no component transform or the matching RCT or ICT, main- and
tile-header COD, COC, QCD, QCC and POC, with coding styles and quantisation
that may differ between the components of a tile, Maxshift region-of-interest
scaling from main- and tile-header RGN, packet headers inline or in PPM or
PPT segments, any progression order, default or explicit precincts, any
layer count, SOP/EPH and every Part 1 code-block style, including tiles in
which a component, or every component, holds no samples. Subsampled or
offset components are returned as planar native planes with their own
origins and dimensions. RPCL and PCRL progression is admitted only over
components whose sampling separations are powers of two, as ISO/IEC
15444-1:2024 B.12.1.3 and B.12.1.4 require; other separations are refused as
invalid input and decode through CPRL or the layer- and resolution-major
orders. Full-image
`DecodeMode::Components` requests are served, for all or selected components;
for a raw J2K or HTJ2K codestream, or a JP2 or JPH file, whose codestream
this path admits, they are served with a quality-layer limit as well, which
the established routes refuse or do not apply, and so are component-mode
partial requests that every profile-scoped partial route declines.
Full-image rendered requests for these raw codestreams and for JP2 files that
wrap them are served by the
[general presentation](jp2-presentation.md#general-presentation); rendered
requests keep the existing single-layer rule for quality-layer limits.

Raw HTJ2K reaches the general path at two points. At codestream admission it
serves every request for a codestream that no native HT route admits. At
request refusal, with the `std` feature, it also serves a component request
for a codestream that a native HTJ2K route admits but whose request that
route refuses as `Unsupported`, such as a reduction, a component selection or
a window outside the route's profile: full-image `DecodeMode::Components`
requests through `decode`, `decode_shape`, `decode_component_info`,
`decode_into` and `IncrementalDecoder`, and partial requests through
`decode_partial`, `decode_partial_into` and their descriptions. A request
that a native route serves keeps its route and output; a refusal other than
`Unsupported`, such as damaged data, still fails closed; and when the general
path refuses the codestream as well, the native refusal stands. Full-image
rendered requests do not fall back.

`decode_partial` serves component requests for these inputs, for the whole
image, a `Region` or a `TileSelection`, at full resolution or at
`ResolutionLevel::Reduced { discard_levels }`, with or without
`max_quality_layers`, but only after every profile-scoped partial route has
declined the request as unsupported, so a request those routes serve keeps
its route and output. A reduction by d
levels returns each selected component on its own grid with the reduced
tile-component bounds ⌈tc / 2^d⌉ of ISO/IEC 15444-1:2024 B.5, equation B-14
(pages 85–86), and `ImageInfo` reports the reduced image area; tiles and
tile-components that hold no samples at that resolution contribute none.
d may not exceed the fewest decomposition levels among the selected
tile-components of any tile; a larger d returns `Unsupported` with
`PartialDecodeMode`. A region is image-relative at full resolution; each
selected component returns the samples of its grid inside the region's
projection at the requested resolution, columns ⌈(XOsiz + x) / (XRsiz ·
2^d)⌉ up to but excluding ⌈(XOsiz + x + width) / (XRsiz · 2^d)⌉, and rows
likewise (ISO/IEC 15444-1:2024 B.2 and B.5), and `ImageInfo` reports the
region's reduced extent on the reference grid. A region whose projection holds
no sample of a selected component, or of the reference grid, returns
`InvalidParameter`. A tile selection is the region of that tile's part of the
image area. A region equal to the whole image is the whole-image request.
`decode_partial_info` describes exactly the image the decode returns,
choosing its route: a multi-tile window is described by the profile-scoped
route that serves it, and a partial request for a JP2 file whose codestream
only the general path decodes is refused with the decode's `Unsupported`
error. The same holds for the HT partial routes, a quality-layer limit and
the native-subsampled profile. `decode_partial_component_info` matches the
decode whenever it resolves descriptors. The compatibility crop, which
serves for example a whole-image request for every component of a
single-tile 9/7 codestream with the irreversible component transform at a
reduction of zero levels, resolves them where every component lies on the
reference grid at separation one from the origin in one sample format.
Profile-scoped routes that do not resolve them refuse with `Unsupported`.
Interleaved output needs every selected component to share one grid and
sample format and otherwise returns `Unsupported` with `ComponentLayout`. A
region decode reads only the tiles it intersects and equals the matching crop
of the whole-image decode; it never crops a full decode. A quality-layer
limit that leaves a code-block with coding passes but no codeword bytes
returns `Unsupported`.
The decoded-sample bound counts the selected components at full resolution,
so a reduction does not admit a larger codestream.
Components above 16 bits are returned as three- or four-byte little-endian
samples, as `SampleFormat::bytes_per_sample` reports, and every sub-band must
fit the classic Tier-1 and HT block stores of 30 magnitude bit-planes.
Each component is bounded to 64 Mi samples and one request to 256 Mi decoded
samples, with every component counted twice when any is above 16 bits.
Constructs outside that envelope return `Unsupported` naming the construct.
A selected component is the reconstructed image component after any inverse
RCT or ICT (ISO/IEC 15444-1:2024 G.2 and G.3, pages 154–155), so selecting a
transformed component alone returns the plane that decoding every component
returns. Several named routes below instead return the transformed codestream
component zero, before the inverse transform, for an explicit selection of
component zero; those outputs are unchanged. Those routes refuse a
quality-layer limit, so the general path serves the same selection with a
limit and returns the reconstructed image component zero, which can differ
from the unlimited request's output. A limit at or above the codestream's
layer count, which selects every layer, is no exception: whether a limit is
given, not how it compares with the layer count, decides which component
zero is returned, so the meaning never depends on a count the caller may not
know. Caller-owned planar output for
a request that the general path serves follows each component's own
descriptor: `decode_component_info` resolves the full-image descriptors and
`decode_partial_component_info` the partial ones, so the selected components
may differ in precision, signedness and sampling. Interleaved caller-owned
output still needs one shared format and grid.

`PartialDecodeOptions::component_domain` set to `ComponentDomain::Codestream`
asks for codestream components before the inverse component transformation,
which Part 4 Class 0 compares (ISO/IEC 15444-4:2024 B.2.3.1.2, page 25). The
default, `ComponentDomain::Image`, is the reconstructed image component. The
transformation couples components zero to two only, so the domains coincide
for other components and wherever no tile signals the transformation. Where
a tile does, a codestream-domain request for component zero is served by one
of the named routes below that reconstruct component zero alone or return it
before the inverse transform, or else by the general path at full or reduced
resolution, which then skips the inverse RCT or ICT for every tile.
For a raw HTJ2K codestream, a whole-image, full-resolution, planar
codestream-domain request for component zero alone, without a quality-layer
limit, is served by the two full-decode HTJ2K routes that return component
zero before the inverse RCT: the
[high-component native route](#high-component-native-output) and the native
component grid with three transformed components
(see [subsampled full native grids](#subsampled-full-native-grids)). The image,
its descriptions and caller-owned output equal those of the full decode's
explicit component-zero selection. Other HTJ2K inputs keep their partial
routes.
Codestream-domain requests for all components or for component one or two of
such an input return `Unsupported` with `PartialDecodeMode`, because their
transformed values can need one more bit than their signalled precision; so do
the prepared Part 1 route and rendered partial output, which have no
codestream-domain form. `emuella_j2k_core::component_domains_differ` reports
whether the two domains differ for a component selection of a raw or wrapped
JPEG 2000 or HTJ2K codestream.
For the Part 4 conformance points this path serves, including the
full-resolution windowed alternatives, see the
[Part 1 J2K class results](testing.md#part-1-j2k-class-results).

## Classic Part 1 regional output with reversible MCT

The positioned-source regional route also admits reversible MCT within the
classic Part 1 envelope: three matching unsigned 8–16-bit
unit-sampled components, reversible 5/3, default-precinct LRCP packets with optional EPH and no SOP, and
exactly one `TPsot=0` part per SIZ tile. `TNsot` may declare one part or leave
the count unspecified; complete sequence validation must still prove the
single part and reconcile SOT, any TLM, `Psot` and terminal EOC. Regional
reconstruction retains all three RCT dependencies but publishes only requested
native RGB components. Other tile-part counts, interleaving, reductions, layer
limits and MCT shapes remain unsupported.

See also the independent [native-plane publication contract](native-planes.md),
[JP2 mapped presentation](jp2-presentation.md), and the mechanism description
in [architecture](architecture.md#classic-reversible-mct-regional-output).

## HTJ2K decoding and support admission

Native HTJ2K decode has a separate staged HTONLY boundary. Structural Part 15
parsing and packet-signalling validity run before support admission. A broader
`Ccap^15` permission does not by itself make a codestream unsupported when the
effective codestream still uses the implemented single-set, ROI-free,
homogeneous, reversible HT path. Actual multiple HT sets, ROI, heterogeneous
state, HTMIX and cleanup magnitude bounds above 18 remain unsupported in
that full-image path; when every native route refuses a raw codestream, or a
native route refuses one of its component requests as `Unsupported`, the
[general Part 1 path](general-part1-decode.md) decodes it instead
([general Part 1 component decode](#general-part-1-component-decode)).
`decode_htj2k_with_workspace` follows `decode`: a `DecodeMode::Components`
request for a raw HTJ2K codestream or JPH file that its native routes refuse
as `Unsupported`, such as a component
subset or a quality-layer limit, is decoded on the general path, without the
workspace, exactly when `decode` serves the same request there, and the image
is the one `decode` returns. Requests that its native routes serve keep their
route and output. It keeps every other refusal and error unchanged, including
those for rendered requests, and still returns `Ok(None)` for an
all-component request that no native route admits. A
separate [irreversible HT foundation](ht-lossy-foundations.md) admits the
selected two-level, no-MCT, unsigned grey/RGB U8/U16_LE profile for full native component output from raw HT and JPH, including the additive
lossy encoder outputs. Use `DecodeMode::Components`, all components, full
resolution and either output layout; the default rendered mode is excluded.
Other irreversible full-image profiles remain unsupported on the native
route, as does rendered projection of the new irreversible profile. Supported full inputs continue
through the existing HT packet, entropy, reconstruction and public image path;
this is not general Part 15 or JPEG 2000 conformance.

The native HTJ2K routes keep HTMIX unsupported, independently of MULTIHT
permission and the HTONLY envelopes below; raw HTMIX codestreams decode only
through the general Part 1 path ([HTMIX decoding](htmix-decoding.md)). The
decoded-pixel claim covers both coding modes: every HTONLY and HTMIX point of
DS0 and DS1 at Classes 0 and 1 qualifies at suite revision 25
([derived-set results](testing.md#revision-25-derived-set-results)).

The [bounded DS0 qualification summary](testing.md#bounded-ds0-result)
records all sixteen selected HTONLY points and their distinct output routes.
Those points do not imply general full-image, rendered or JPH decode support.
Structural inspection also does not prove complete packet validity: the
bounded SINGLEHT validator skips every CAP Mixed declaration, including
homogeneous-effective HT neighbours.

## JPH inspection

JPH inspection enforces the bounded Annex D signature, `jph ` file type and
`jph ` compatibility membership,
inherited `jp2h` structure including optional-box dependencies, complete HTJ2K
`jp2c`, and first-codestream header-consistency boundary before decode
admission. The JPH unknown-colour/no-`colr` form is structurally accepted but
remains unsupported for rendered colour interpretation. Unknown legal boxes
are preserved, while optional presentation, alpha, multiple-codestream
composition, HTMIX and codec profiles outside the documented subset remain
unsupported.

## Full native component grids

### Subsampled full native grids

A separate native-grid full decode route admits one unsigned 8-bit subsampled
component, one tile/part, three effective reversible 5/3 levels, one through
six LRCP layers and one effective precinct per resolution. Main COC/QCC
overrides resolve before reconstruction; component origins must be aligned to
eight native samples. Use component mode, planar output and all components or
component zero. `ImageInfo` and `decode_shape` retain reference-image dimensions;
`Image::component_info` describes the actual native plane and its origin and
sampling, and `decode_component_info` returns the same descriptors without
decoding. A planar `decode_into` target takes one plane per descriptor; a
plane sized to the reference image is refused before any sample is written.
No resampling is performed. JPH, rendered/interleaved output, MCT,
other transform phases, regions, reductions and layer limits are outside this
route.

The same native-grid preparation also admits three matching unsigned 8-bit
sampled components with reversible MCT across one to 64 tiles, one part per
tile. Each native tile-component origin must be aligned to eight samples;
the three-level, one-to-six-layer LRCP and single-precinct limits above still
apply. Explicitly select component zero in planar component mode to obtain
the transformed codestream component before inverse RCT. All-component output,
other selections, RGB presentation and JPH remain unsupported for this branch.
Native tile bounds are assembled without resampling. The aggregate native
component sample count is limited to 16 Mi samples before packet preparation.

### High-component native output

A separate high-component native route qualifies locked P0.13 HTONLY. It
accepts four through 257 unit-sampled 8–16-bit components in one zero-origin
tile/part of at most 64×64 samples. Every effective main COD/COC has one
reversible 5/3 level, one RLCP layer, MCT, 32/64-sample block axes and explicit
128×128/256×256 precincts without SOP/EPH. Main POC partitions all components
into two adjacent complete volumes, first RLCP then CPRL; resolution bounds
are clipped to actual resolutions. Main QCD/QCC resolves reversible quantisers
for every component, with positive exponents and at most 30 ROI-extended
magnitude bits. One main Maxshift assignment of 1–15 must name an unselected
component. The first three MCT component formats match; later native formats
may differ. Every packet is validated, but only component zero is reconstructed
before inverse RCT. Use full `decode` or `decode_htj2k_with_workspace` with
explicit planar component zero in component mode; `decode_shape` shares the
admission. All-component support inspection remains unsupported. Other
selections, partial requests, layer limits, tile overrides, packet relocation,
HTMIX and JPH/rendered output remain outside this route.

Component zero is in the codestream domain, so it differs from the general
Part 1 path's image-domain component zero. Asked for component zero in the
codestream domain, the general path returns the route's samples bit for bit,
and the forward RCT of the general path's image-domain components 0 to 2
reproduces them ([emuella-j2k#191](https://github.com/emuella/emuella-j2k/issues/191)).

## Native reduced and regional requests

### Maxshift native window

A separate raw native ROI window route admits one unit-sampled component with
1–16-bit signed or unsigned precision, zero origins, one reversible 5/3 level,
32/64-sample block axes, 128×128/256×256 precincts and one through eight layers.
Main POC must resolve the PCRL COD to one complete LRCP volume. One tile-zero,
component-zero Maxshift assignment of 1–15 is restored before synthesis;
effective QCD/QCC must be reversible and the ROI-extended magnitude width must
fit 30 bits. Tiles have 32/64/128-sample axes, at most 64 tiles, and one payload
part followed by at most three empty parts. TLM and informational CRG are
validated; inline SOP/EPH is supported. Explicitly select planar component zero
with a full-resolution region inside tile zero. All tiles' packets are checked,
but only tile zero is reconstructed and cropped without resampling. This
qualifies both locked P0.03 and P0.15 full-resolution window alternatives.
Full-image decode, reduced alternatives, other ROI assignments, functional
tile-header overrides, packet relocation, HTMIX and JPH/rendered output remain
outside this route.

### Two-level reduced component output

Native partial component output adds bounded HTONLY reconstruction branches
behind one request shape. A raw origin-aligned single-tile codestream with five
decomposition levels and one-layer LRCP packets on the existing
single-effective-precinct inline-header route may select transformed component
0 at two discarded resolution levels. The reversible 5/3 branch requires three
matching unsigned 8-bit unit-sampled components, MCT and the existing
no-quantisation QCD contract. The irreversible 9/7 branch instead requires
exactly one unsigned 8-bit unit-sampled component, no MCT, exactly one
main-header scalar-expounded QCD and no component or tile overrides. The
planar output is reconstructed at its exact reduced geometry before inverse
colour transformation. JPH, rendered output, other selections or reductions,
regions, tile requests, quality-layer limits, heterogeneous coding or
quantisation, ROI, HTMIX and other irreversible HT shapes remain unsupported by
this route.

### Raw lossy U16 greyscale partial output

The lossy encoder's raw unsigned greyscale `U16_LE` output has an independent
partial component-zero route. A no-region request admits exactly one or two
discarded resolution levels. A spatial request must provide one contained,
non-empty, image-relative half-open full-resolution region and may select full,
discard-one or discard-two output. Each half-open endpoint is projected
independently with ceiling division; `decode_partial_component_info` reports
that projected origin and shape. The route validates the complete packet
stream, entropy-decodes selected whole blocks only and reconstructs bounded
coefficient and 9/7 synthesis windows without an application-visible halo,
full decode/crop, resampling or a full-resolution output plane for small
requests. Owned, reusable-workspace and padded caller output are byte-exact;
caller bytes and padding remain unchanged on every failure. JPH, RGB, U8,
signed, rendered or interleaved output, other component selections, tiles,
layer limits and discard above two remain unsupported on this native route.

### Irreversible transformed component at reduction three

A separate reduction-three request selects transformed component zero from a
raw zero-origin single tile/part with three matching unsigned 8-bit unit-sampled
components, MCT, six 9/7 levels, twenty RLCP layers, 64×64 HTONLY blocks and
explicit 128×128 precincts at every resolution. Main QCD and optional QCC
resolve to scalar-expounded quantisation for every component. The shared packet
walker validates all layers, components and precincts; reconstruction retains
component zero through resolution three, before inverse ICT. The reference
image is bounded to 16 Mi samples per component before packet preparation.
Only planar component-zero output without a region, tile or layer limit is
admitted. JPH, rendered output, other reductions, COC, tile-header overrides,
ROI, packed/inline packet markers and HTMIX remain outside this branch.

### Heterogeneous reversible component at reduction five

A heterogeneous reversible reduction-five route selects raw component zero
from one zero-origin tile/part with three unit-sampled components. Each may
have its own signedness, 8–16-bit precision, effective main COD/COC coding and
QCD/QCC no-quantisation exponents. Component zero has six decomposition levels;
the others have six through eight. CPRL uses one through thirty layers,
32/64-sample block axes and explicit 128×128 or 256×256 precincts. Inline
SOP/EPH is supported. All packets and quantisers are validated; only component
zero through resolution one is reconstructed, retaining its native precision
and signedness. The 16 Mi-sample reference-plane bound applies before packet
preparation. Only planar component-zero output without region, tile or layer
limits is admitted; MCT, sampling, tile overrides, ROI, HTMIX, JPH and rendered
output remain outside this route. This qualifies the locked P0.08 HTONLY point.

### Sampled scalar-derived component at reduction three

A separate scalar-derived reduction-three route selects raw component zero
from one zero-origin tile/part with four unsigned 8-bit components sampled
1×1, 1×1, 2×2 and 2×2. Effective main COD/COC resolves 6/3/6/6 levels,
9/7 for the first three components and 5/3 for the fourth, no MCT, one through
seven PCRL layers, 32×32 blocks and explicit square 128/256 precincts.
QCD/QCC resolves scalar-derived component zero, scalar-expounded components
one/two and reversible component three; every resolved exponent is positive
and its guard-adjusted magnitude width is at most 30 bits. All components and
packets are validated, but only component zero through resolution three is
reconstructed. The 16 Mi-sample reference-plane limit applies before packet
preparation. This qualifies the locked P0.05 HTONLY point with planar
component-zero output; other selections, reductions, regions, tile/layer
requests, inline packet markers, tile overrides, ROI, HTMIX, JPH and rendered
resampling remain outside this route.

### Heterogeneous reduced ROI component

A separate heterogeneous reduced ROI route qualifies locked P0.06 HTONLY.
It selects planar native component zero at reduction three, from a zero-origin
single tile/part with four independently signed or unsigned 8–16-bit components
sampled 1×1, 2×1, 1×2 and 2×2. Effective main COD/COC has six levels, 9/7
for components zero through two and 5/3 for three, 64×64 HTONLY blocks, one
through four RPCL layers, no MCT or inline SOP/EPH, and explicit square
128/256 precincts. Main QCD/QCC resolves scalar-expounded zero through two
and reversible three, with positive exponents and at most 30 ROI-extended
magnitude bits. Exactly one component-zero main RGN and one tile RGN have
shifts 1–15; the tile overrides the main and its effective shift must be 1–9.
Every component's packets are validated; only zero through resolution three
is reconstructed. ROI magnitudes are restored before dequantisation and 9/7
synthesis, preserving the native precision and signedness. The 16 Mi-sample
reference-plane preflight applies before packet preparation. Full-image decode,
other selections/reductions, region/tile/layer requests, additional tile
overrides, POC, relocation, HTMIX and JPH/rendered output remain unsupported
on this native route.

### Tile-progression native window

A separate tile-progression native window route qualifies locked P0.07 HTONLY.
It admits three independently signed or unsigned 8–16-bit unit-sampled
components, zero origins, three reversible 5/3 levels, one through eight RLCP
layers, 32/64-sample block axes, explicit 128×128/256×256 precincts and optional
SOP/EPH. Tiles have 32/64/128-sample axes and the grid has at most 256 tiles.
Tile zero has two parts with successive LRCP POC volumes: a prefix of the
resolutions, then a complete volume whose already-seen packets are skipped.
All other tiles have one part and inherit RLCP. Main QCD supplies bounded
reversible quantisation; no component or tile coding/quantisation override,
ROI, MCT, main POC or packet relocation is admitted. The input is bounded to
64 MiB before packet work. Every tile/component packet is validated, using
tile-local header scopes; only component zero of tile zero is reconstructed.
Explicitly select a full-resolution planar component-zero region inside tile
zero. Native precision and signedness are preserved without resampling.
Full-image decode, other requests, HTMIX and JPH/rendered output remain outside
this route. This bounded qualification is not general Part 15 conformance.
