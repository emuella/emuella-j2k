# Decoder profile contracts

This document records the exact selected Part 1 and HTJ2K inspection and native
decode requests exposed by the public API. Start with the
[supported-profile overview](supported-profiles.md) to choose an operation;
inspection, packet validity, decode admission and a particular output request
are separate claims. These bounds describe implemented routes, not general
JPEG 2000 or Part 15 conformance. Unless a section says otherwise, nearby
formats, requests and output modes do not inherit its support.

## General Part 1 component decode

The [general Part 1 path](general-part1-decode.md) decodes every classic
Part 1 codestream that this decoder admits, raw or in a JP2 file, directly or
through its [domain adapter](testing.md#equivalence-by-route). It also
decodes HTJ2K codestreams whose CAP marker declares only Part 15, raw or
in admitted JP2 and JPH files. That includes the HTDECLARED and MIXED
code-block populations. In a MIXED tile-component with mixed style, the
decoder discovers the coding method of each code-block
(ISO/IEC 15444-15 A.3.2 and A.4, PDF pages 36–38, see
[HTMIX decoding](htmix-decoding.md)). It currently admits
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
orders.

Full-image `DecodeMode::Components` requests can select all or some components
and limit the quality layers. The [general presentation](jp2-presentation.md#general-presentation)
serves full rendered requests for raw J2K and HTJ2K codestreams and for JP2
and JPH files. Full rendered requests refuse explicit quality-layer limits.

The general decoder reports `general-part1` or, for the component-zero
selections described below, `general-part1-domain-adapter`. The adapter
preserves samples before the inverse component transformation. Once it
accepts a request, a reconstruction failure is final. A one-component HT
grid needs no adapter because the two domains coincide. With `std`, an HT
grid can admit a codestream while declining a particular selection,
reduction or window. In that case an `Unsupported` result can still allow
general admission for that request. Other errors, including damaged data,
stand. The narrower [HT workspace admission](#htj2k-decoding-and-support-admission)
governs when that API returns `Ok(None)`.

`decode_partial` accepts the whole image, a `Region` or a `TileSelection`,
at full resolution or at `ResolutionLevel::Reduced { discard_levels }`,
with or without `max_quality_layers`. A reduction by d
levels returns each selected component on its own grid with the reduced
tile-component bounds ⌈tc / 2^d⌉ of ISO/IEC 15444-1:2024 B.5, equation B-14
(pages 85–86), and `ImageInfo` reports the reduced image area; tiles and
tile-components that hold no samples at that resolution contribute none. d may
not exceed the fewest decomposition levels among the selected tile-components
of the tiles the request reads: every tile for the whole image, and for a
region or tile selection the tiles that hold a sample of a selected component
inside it at full resolution. Nor may it reach past a level that [splits one
direction](part2-arbitrary-decomposition.md#what-callers-see). A larger d
returns `Unsupported` with `PartialDecodeMode`, whose detail says which of the
two it is. A region is image-relative at full resolution; each selected
component returns the samples of its grid inside the region's projection at the
requested resolution, columns ⌈(XOsiz + x) / (XRsiz · 2^d)⌉ up to but excluding
⌈(XOsiz + x + width) / (XRsiz · 2^d)⌉, and rows likewise (ISO/IEC 15444-1:2024
B.2 and B.5), and `ImageInfo` reports the region's reduced extent on the
reference grid. A region whose projection holds no sample of a selected
component, or of the reference grid, returns `InvalidParameter`. A tile
selection is the region of that tile's part of the image area. A region equal
to the whole image is the whole-image request. `decode_partial_info` describes
the output geometry for the same request as the decode. A damaged packet
can still cause reconstruction to fail after a successful description.
`decode_partial_component_info` matches the decode whenever it resolves
descriptors. A partial request that the domain adapter does not admit, for
example a whole-image request for every component of a single-tile 9/7
codestream with the irreversible component transform at a reduction of zero
levels, goes to the general Part 1 path, which resolves them. Interleaved
output needs every selected component to share one grid and sample format and
otherwise returns `Unsupported` with `ComponentLayout`. A region decode reads
only the tiles it intersects and equals the matching crop of the whole-image
decode. A classic code-block with coding passes but no bytes in the selected
layers decodes through the end-of-data fill. An [undecided mixed block](htmix-decoding.md#discovering-a-code-blocks-method)
that a request needs returns `Unsupported`. The decoded-sample bound counts
the window a request decodes at its resolution.
Components above 16 bits are returned as three- or four-byte little-endian
samples, as `SampleFormat::bytes_per_sample` reports, and every sub-band must
fit the classic Tier-1 and HT block stores of 30 magnitude bit-planes. One
request is bounded to 256 Mi decoded samples, with every component counted
twice when any is above 16 bits. Full `decode` also limits each component to
64 Mi samples, except on a single tile of the HTJ2K lossless profile.
[Planar component writes](caller-owned-output.md) and partial requests can
admit larger components. A window of a tile whose whole planes
exceed 256 Mi samples is also refused when synthesising one of its
tile-components would hold more than 8 Gi samples, which only an irreversible
window of a few rows or columns and tens of millions of samples long reaches
([general path limits](general-part1-decode.md#limits)). Constructs outside
that envelope return `Unsupported` naming the construct. A selected component
is the reconstructed image component after any inverse RCT or ICT (ISO/IEC
15444-1:2024 G.2 and G.3, pages 154–155), so selecting a transformed component
alone returns the plane that decoding every component returns. Several
admissions below, each served by the domain adapter, instead return the
transformed codestream component zero, before the inverse transform, for an
explicit selection of component zero; those outputs are unchanged. Those
admissions refuse a quality-layer limit, so the general path serves the same
selection with a limit and returns the reconstructed image component zero,
which can differ from the unlimited request's output. A limit at or above the
codestream's layer count, which selects every layer, is no exception: whether a
limit is given, not how it compares with the layer count, decides which
component zero is returned, so the meaning never depends on a count the caller
may not know. Caller-owned planar output for a request that the general path
serves follows each component's own descriptor: `decode_component_info`
resolves the full-image descriptors and `decode_partial_component_info` the
partial ones, so the selected components may differ in precision, signedness
and sampling. Interleaved caller-owned output still needs one shared format and
grid.

`PartialDecodeOptions::component_domain` set to `ComponentDomain::Codestream`
asks for codestream components before the inverse component transformation,
which Part 4 Class 0 compares (ISO/IEC 15444-4:2024 B.2.3.1.2, page 25). The
default, `ComponentDomain::Image`, is the reconstructed image component. The
transformation couples components zero to two only, so the domains coincide
for other components and wherever no tile signals the transformation. Where
a tile does, a codestream-domain request for component zero is served by the
domain adapter where one of the admissions below admits it, or else by the
general path at full or reduced resolution, which then skips the inverse RCT
or ICT for every tile.
For a raw HTJ2K codestream, a whole-image, full-resolution, planar
codestream-domain request for component zero alone, without a quality-layer
limit, of an input that the
[high-component admission](#high-component-native-output) or the native
component grid with three transformed components
(see [subsampled full native grids](#subsampled-full-native-grids)) admits is
served by the domain adapter, route `general-part1-domain-adapter`. The image,
its descriptions and caller-owned output equal those of the full decode's
explicit component-zero selection. Other HTJ2K codestream-domain requests
are served as those of any other input.
Codestream-domain requests for all components or for component one or two of
such an input return `Unsupported` with `PartialDecodeMode`, because their
transformed values can need one more bit than their signalled precision.
In memory, `prepare_part1_decode` accepts planar codestream-domain requests
that the general path serves without the adapter. Positioned preparation
uses the image domain. Rendered partial output has no codestream-domain
form. `emuella_j2k_core::component_domains_differ` reports
whether the two domains differ for a component selection of a raw or wrapped
JPEG 2000 or HTJ2K codestream.
For the Part 4 conformance points this path serves, including the
full-resolution windowed alternatives, see the
[Part 1 J2K class results](testing.md#part-1-j2k-class-results).

Two classic Part 1 shapes, raw or as a JP2 file's codestream, keep a
component-zero admission: the 257-component 1 by 1 progression and ROI shape
of Profile-0 P0.13, and the 256 by 256 shape of Profile-0 P0.10 with three
components sampled 4 by 4 and reversible MCT
([testing](testing.md#profile-0-p010-subsampled-reversible-mct-component)).
A whole-image planar component-mode request for component zero alone, without
a quality-layer limit or best-effort decode, of an input either admits goes
to the domain adapter, route `general-part1-domain-adapter`, which returns
codestream component zero before the inverse RCT. `ImageInfo` and
`decode_shape` describe component zero's own grid, 64 by 64 for P0.10, where
a codestream-domain partial request of the same input describes the
reference grid. `decode_component_info` refuses the request with
`ComponentLayout`. Every other full-decode request of these shapes goes to
the general Part 1 path in the image domain.

Two further classic Part 1 shapes, raw or as a JP2 file's codestream, keep a
reduced component-zero admission: the five-level reversible MCT shape of
Profile-0 P0.14 at two discarded levels, and the six-level irreversible MCT
shape of Profile-0 P0.04 at three. A planar partial request for component
zero at that reduction, without a region, tile or quality-layer limit, of an
input either admits goes to the domain adapter, in either component domain;
it returns codestream component zero before the inverse component
transformation. A refusal of a request that an adapter predicate admits, HT
or classic, is that request's answer: it is never answered in the image
domain instead.

## Classic Part 1 regional output with reversible MCT

Positioned sources decode on the general Part 1 path, so their regional
requests of classic Part 1 codestreams with reversible MCT follow the
[general Part 1 component decode](#general-part-1-component-decode) contract:
regional reconstruction retains all three RCT dependencies but publishes only
the requested components. The bounded positioned-source regional admission
that once required three matching unsigned 8–16-bit unit-sampled components,
default-precinct LRCP packets and one tile-part per tile is retired
([retired bounded routes](#retired-bounded-routes)).

See also the independent [native-plane publication contract](native-planes.md),
[JP2 mapped presentation](jp2-presentation.md), and the mechanism description
in [architecture](architecture.md#classic-reversible-mct-regional-output).

## HTJ2K decoding and support admission

Structural Part 15 parsing and packet-signalling validity run before support
admission. Every HTJ2K request that the decoder serves runs on the
[general Part 1 path](general-part1-decode.md), or on its domain adapter for
the codestream-component admissions below
([general Part 1 component decode](#general-part-1-component-decode)); the
native HTJ2K routes that once served selected HTONLY profiles are retired
([retired bounded routes](#retired-bounded-routes)).
`decode_htj2k_with_workspace` is a compatibility operation with a distinct
return contract. Its workspace retains no storage. Use `decode` when every
supported format should produce an image or an error.

| Input or request | `decode_htj2k_with_workspace` | `decode` |
|---|---|---|
| Admitted raw lossless HT greyscale, native components | `Ok(Some(image))` | `Ok(image)` |
| Ordinary classic Part 1 greyscale, all components | `Ok(None)` | `Ok(image)` |
| That lossless HT input at 16 bits, rendered | `Unsupported` with `ColorModel` | Rendered image |
| Component index 1 on that single-component HT input | `Unsupported` with `ComponentLayout` | `InvalidParameter` |
| Empty bytes | `TruncatedInput` | `TruncatedInput` |

These are [tested examples](../crates/emuella-j2k-test-support/tests/decode_choices.rs).
`None` also occurs for all-component requests on some supported HT inputs.
It is neither a format test nor the result of catching every error.
Input validation and budget checks can fail before the optional decision.
For an unsupported raw HT or JPH component request, the general decoder
can still supply an image. If that retry fails or needs the domain adapter,
the initial refusal stands. This retry excludes rendered requests.
See [choosing a decoder](rust-api.md#choosing-a-decoder) for migration.

HTMIX codestreams decode through the general Part 1 path
([HTMIX decoding](htmix-decoding.md)), independently of MULTIHT permission
and the HTONLY envelopes below. The decoded-pixel claim covers both coding
modes: every HTONLY and HTMIX point of
DS0 and DS1 at Classes 0 and 1 qualifies at suite revision 25
([derived-set results](testing.md#revision-25-derived-set-results)).

The [bounded DS0 qualification summary](testing.md#bounded-ds0-result)
records all sixteen selected HTONLY points and the routes that served them.
Structural inspection does not prove complete packet validity: the bounded
SINGLEHT validator skips every CAP Mixed declaration, including
homogeneous-effective HT neighbours.

## JPH inspection

JPH inspection checks the Annex D signature, `jph ` file type and
compatibility membership, the inherited `jp2h` structure and optional-box
dependencies, complete HTJ2K `jp2c` data and consistency of the first
codestream with the header. It preserves unknown legal boxes. Admitted
[HTMIX](htmix-decoding.md) codestreams can supply both native components
and rendered channels.

[JPH presentation](jp2-presentation.md#jph) can apply palettes, component
mapping, channel definitions and one whole-image opacity channel. For
example, [colour code points](colour-code-points.md) can render reordered
channels with straight opacity as `Rgba`. That conversion refuses
premultiplied opacity. A JPH file signalling unknown colour may omit
`colr`. Its native components can still decode, but rendering returns
`Unsupported` with `ColorModel`. Ordinary file decode does not compose
multiple codestreams.

## Full native component grids

### Subsampled full native grids

With `std`, the raw HTONLY component-grid profile admits one subsampled
component in one tile or three matching subsampled components with reversible
MCT in one to 64 tiles. Both shapes require unsigned 8-bit samples, one
tile-part per tile, three effective reversible 5/3 levels, one to six LRCP
layers and one effective precinct per resolution. Main COC/QCC overrides
resolve before reconstruction. Each tile-component origin must be aligned
to eight native samples. The profile limits all native components together
to 16 Mi samples before packet preparation.

For full planar `DecodeMode::Components` output on these raw grids, choose
the selection according to the samples you want.

| Grid and request | Samples |
|---|---|
| One component, all or component zero | The single native plane. The two domains coincide. |
| Three components, explicit component zero alone without a layer limit | Transformed component zero before inverse RCT, through the domain adapter. |
| Three components, all or another selection such as component one alone | Reconstructed image components after inverse RCT, through the general decoder. |
| Three components, component zero with a positive layer limit | Reconstructed image component zero, even if the limit includes every layer. |

For the three-component grid, `decode_partial` with component zero in the
default image domain also returns the reconstructed plane without a layer
limit. Use the [codestream domain](#general-part-1-component-decode) to
request the transformed plane explicitly.

`ImageInfo` and `decode_shape` retain reference-image dimensions.
`Image::component_info` and `decode_component_info` give each plane's
native size, origin and sampling. Supply `decode_into` with one plane per
descriptor. A plane sized to the larger reference grid fails before any
write. Interleaved component output requires image-sized planes. Raw
greyscale and RGB rendering refuse these subsampled grids. The profile
also retains its [JP2 and JPH wrapper refusal](jp2-presentation.md#jph).
Subsampled codestreams outside this profile can still decode under the
[general limits](general-part1-decode.md#limits).

### High-component native output

A high-component admission predicate, kept from a retired native route,
qualifies locked P0.13 HTONLY. It accepts four through 257 unit-sampled 8–16-bit components in one zero-origin
tile/part of at most 64×64 samples. Every effective main COD/COC has one
reversible 5/3 level, one RLCP layer, MCT, 32/64-sample block axes and explicit
128×128/256×256 precincts without SOP/EPH. Main POC partitions all components
into two adjacent complete volumes, first RLCP then CPRL; resolution bounds
are clipped to actual resolutions. Main QCD/QCC resolves reversible quantisers
for every component, with positive exponents and at most 30 ROI-extended
magnitude bits. One main Maxshift assignment of 1–15 must name an unselected
component. The first three MCT component formats match; later native formats
may differ. Every packet is validated before admission. Use full `decode` or
`decode_htj2k_with_workspace` with explicit planar component zero in component
mode; `decode_shape` shares the admission, and `decode_component_info` refuses
the request. The domain adapter, route `general-part1-domain-adapter`, serves
an admitted request from the general Part 1 path in the codestream domain,
before inverse RCT. Other selections, layer limits, tile overrides,
packet relocation, HTMIX and JPH or rendered output fall outside this
adapter admission. The general decoder can still serve component requests.
For example, inspection reports the 257-component test codestream as
supported. Selecting component 256 or wrapping that codestream in JPH and
selecting component zero returns image-domain samples.

The adapter's component zero can differ from the general decoder's
image-domain component zero. The retired route's samples equal
the general path's codestream-domain component zero bit for bit, and the
forward RCT of the general path's image-domain components 0 to 2 reproduces
them ([emuella-j2k#191](https://github.com/emuella/emuella-j2k/issues/191)).

## Native reduced and regional requests

### HT ROI and tile-progression windows

The general Part 1 path decodes the full-resolution component-zero windows of
the locked DS0 P0.03 and P0.15 HTONLY points, with their one-level Maxshift ROI
envelope, and of P0.07 HTONLY, with its tile-progression envelope. It serves
them as it serves any window: a region anywhere in the image, at any reduction,
for any component selection, reading the packets of only the tiles the region
intersects. The bounded native route that once served windows inside tile zero
of these envelopes, `ht-roi-window`, is retired; the general path returns the
same samples, `ImageInfo` and component descriptors for every window that
route served. Inspection still walks every packet of these envelopes and
reports SINGLEHT contradictions as invalid. The
[compatibility notes](#retired-bounded-routes) list the requests whose outcome
changed.

### Transformed component zero at reduction two

A raw origin-aligned single-tile codestream with five decomposition levels,
one-layer LRCP packets on the existing single-effective-precinct
inline-header route, and three matching unsigned 8-bit unit-sampled components
with MCT and the existing no-quantisation 5/3 QCD contract may select
transformed component 0 at two discarded resolution levels, as planar output
without a region, tile or quality-layer limit. This admission predicate is
kept from the retired `ht-reduced-two-level-reversible-mct` branch. A request
it admits is served by the domain adapter: the general Part 1 path decodes it
with `before_component_transform` set, so it returns component 0 at its exact
reduced geometry before the inverse colour transformation, in either requested
component domain, as the retired branch did. Its route is
`general-part1-domain-adapter`. Any other request, including the same input
with a quality-layer limit or with four decomposition levels, is served by
the general path in its requested domain. The retired
`ht-reduced-two-level-irreversible` branch, for one unsigned 8-bit 9/7
component without MCT, returned what the general path returns; the general
path now serves it.

### Raw lossy U16 greyscale partial output

The general Part 1 path decodes the partial requests of the lossy encoder's
raw unsigned greyscale `U16_LE` output as it decodes any partial request:
a region, tile or reduction, for any component selection it admits, in
either layout, owned, into a reusable workspace or into padded caller
output. The native route that once served component zero of this output at
up to two discarded levels, `ht-lossy-partial` (R14), is retired; the
general path returns the same samples, `ImageInfo` and component
descriptors for every request it served
([retired bounded routes](#retired-bounded-routes)).

### Irreversible transformed component at reduction three

A reduction-three request may select transformed component zero from a raw
zero-origin single tile/part with three matching unsigned 8-bit unit-sampled
components, MCT, six 9/7 levels, twenty RLCP layers, 64×64 HTONLY blocks and
explicit 128×128 precincts at every resolution. Main QCD and optional QCC
must resolve to scalar-expounded quantisation for every component, the shared
packet walker validates all layers, components and precincts, and the
reference image is bounded to 16 Mi samples per component before packet
preparation. Only planar component-zero output without a region, tile or
quality-layer limit is admitted; COC, tile-header overrides, registration,
ROI, packed/inline packet markers and HTMIX remain outside. This admission
predicate is kept from the retired `ht-reduced-six-level-irreversible-mct`
branch. A request it admits is served by the domain adapter, which returns
component zero through resolution three before inverse ICT, in either
requested component domain; any other request is served by the general path
in its requested domain.

### Heterogeneous and sampled reduced component zero

The general Part 1 path decodes the reduced component-zero requests of the
locked P0.08 HTONLY point, with its heterogeneous reversible CPRL envelope at
reduction five, and of P0.05 HTONLY, with its sampled scalar-derived PCRL
envelope at reduction three, as it decodes any reduced request. The bounded
branches that once served them, `ht-reduced-heterogeneous-reversible` and
`ht-reduced-scalar-derived`, are retired; the general path returns the same
samples, `ImageInfo` and component descriptors in both component domains.
Inspection still walks every packet of these envelopes.

### Heterogeneous reduced ROI component

The general Part 1 path decodes the reduced component-zero request of the
locked P0.06 HTONLY point, with its four sampled components in one RPCL tile,
a component-zero Maxshift ROI whose tile RGN overrides the main one, and
reduction three, as it decodes any reduced request. It reconstructs the
restored ROI coefficients with the reconstruction parameter one half, as it
does every other coefficient (ISO/IEC 15444-1:2024 E.1.1.2, physical page
130, retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`). The retired
`ht-reduced-roi` branch that once served the request used zero for the ROI
coefficients, so the samples changed while
`ImageInfo` and the component descriptors did not
([retired bounded routes](#retired-bounded-routes)). Inspection still walks
every packet of the envelope.

## Retired bounded routes

A bounded decode route is retired when the general Part 1 path returns the same
samples, `ImageInfo`, component descriptors and caller-owned output for every
point and fixture the route served
([bounded-route equivalence](testing.md#bounded-route-equivalence)). These
notes record each retired route and every request whose outcome changed. A
request that still fails may report a different `Unsupported` feature or
detail; that is not a breaking change. A request that the retired route
refused may now succeed on the general path. One retired route returned
different samples: `ht-reduced-roi` and `part1-reduced-roi-irreversible`,
whose samples differ from the general path's only in a reconstruction
parameter that the decoder may choose, and whose points the general path
passes within their limits. `owned-baseline` returned wrong samples for one
kind of request, which the general path corrects, and so did
`ht-lossless-native`, whose component subsets the general path corrects. Two
retired routes returned different component descriptors:
`compatibility-crop`, whose HTJ2K and JPH descriptors carried no
`source_component`, for which the owner accepted the general path's
descriptors; and `ht-lossless-native`, whose descriptors placed every
component at zero on an image with another origin, which the general path
corrects.

These corrections reach a consumer only when it repins to a codec that
carries them. In particular, a consumer pinned to a codec before
emuella-j2k#253 (`53314605a6860af0a1493c2be7046ac4b3226539`) keeps
`owned-baseline`'s wrong planes for the sampled 9/7 components that the
table below describes until it repins.

`DecodeLimits` derives `PartialEq` and `Debug` over a private record of
whether `DecodeLimits::with_max_threads` set the thread budget, so
`DecodeLimits::default().with_max_threads(1)` compares unequal to, and
prints differently from, `DecodeLimits::default()`, whose `max_threads` also
reads as one. The two decode differently in a build with the `parallel`
feature, where the default takes the parallelism of rayon's current pool.

| Retired route | Points it served | Changed outcomes |
|---|---|---|
| `ht-roi-window` (HT ROI and tile windows) | DS0 Class 0 P0.03, P0.07, P0.15 | A window of these envelopes that crosses the edge of tile zero was already served by the general path. A window inside tile zero of a codestream with a malformed packet in another tile now decodes, because the general path reads the packets of only the tiles a window intersects; the retired route walked every tile and refused it. A request that reads the malformed packet still fails. One such packet lacks the EPH marker that its COD requires (ISO/IEC 15444-1:2024, Table A.13 and A.8.2, PDF pages 47 and 61, retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`), so the codestream is invalid, yet a window that does not read the packet decodes; the window's samples equal those of the unmutated codestream. |
| `ht-reduced-heterogeneous-reversible`, `ht-reduced-scalar-derived` and `ht-reduced-two-level-irreversible` (R15 reduced component branches) | DS0 Class 0 P0.08, P0.05 and P0.09 | A codestream inside these envelopes whose headers are valid but whose packet data is damaged now has its description returned by `decode_partial_info` and `decode_partial_component_info`, because the general path describes a request from its headers; the retired branches walked every packet first and refused it. Decoding it still fails without touching caller storage. A request outside the envelopes that the retired branches refused as unsupported may report a different `Unsupported` feature or detail. |
| `ht-reduced-six-level-irreversible-mct` and `ht-reduced-two-level-reversible-mct` (R15 transformed component branches) | DS0 Class 0 P0.04 and P0.14 | None. Their admission predicates are kept, and the domain adapter, route `general-part1-domain-adapter`, returns the same output in both component domains. |
| `ht-reduced-roi` (R15 reduced ROI branch) | DS0 Class 0 P0.06 | Its request returns different samples with the same `ImageInfo` and component descriptors. The branch reconstructed ROI coefficients with the reconstruction parameter zero and the general path uses one half, both permitted (ISO/IEC 15444-1:2024 E.1.1.2, equation E-6, PDF page 130, retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`). Against the Part 4 reference, P0.06 now compares at peak error 28 and MSE 46.6543, where the branch gave 27 and 50.1348; the limits are 109 and 743. A codestream inside the envelope whose headers are valid but whose packet data is damaged now has its description returned by `decode_partial_info` and `decode_partial_component_info`; decoding it still fails without touching caller storage. |
| `ht-high-component`, `ht-native-component-grid` and `ht-codestream-component-zero` (R5, R6 and R16) | DS0 Class 0 P0.02, P0.10 and P0.13; DS0 Class 1 P0.02 component 0 | No request changes between success and refusal. The admission predicates of R5 and of R6's three-component shape are kept, and the domain adapter, route `general-part1-domain-adapter`, returns the same output for the full and partial requests that R5, R6 and R16 answered; the general Part 1 path serves R6's single-component shape. `decode_component_info` keeps R5's refusal. A request of an admitted shape whose HT cleanup data is damaged so that its suffix length is out of bounds, which these routes refused as an `Unsupported` code-block segment layout, is now refused as `InvalidInput`; through `decode_htj2k_with_workspace` the single-component grid had given the `Unsupported` refusal where `decode` already gave `InvalidInput`. Caller storage stays unwritten. |
| `part1-p0-13-high-component-progression` and `part1-p0-10-subsampled-reversible-mct` (R9 and R10) | Classic Part 1 Profile-0 P0.13 and P0.10 component zero; no Part 4 record reaches them, because the runners ask the general path for the codestream domain | None. Their admission predicates are kept, and the domain adapter, route `general-part1-domain-adapter`, returns the same samples, `ImageInfo`, component descriptors and caller-owned output, with a shape adapter that keeps P0.10's 64 by 64 description. `decode_component_info` keeps their refusal. A probe of every public API on both fixtures, raw and in JP2, and on their truncated, damaged and malformed-marker neighbours gave the same answer before and after, apart from the route name. |
| `part1-p0-08-heterogeneous-reversible`, `part1-p0-07-progression-change` and `part1-multitile-region` (R17, R18 and R21) | Classic Part 1 Profile-0 P0.08 component zero at reduction five and the P0.07 window of tile zero's component zero; none for R21, which the public dispatch never reached | None. The general Part 1 path returns the same samples, `ImageInfo`, component descriptors and caller-owned output for the requests that R17 and R18 served. R21's request was already answered by the general path, whose component descriptor gives an `x_origin` of 2 where the route gave 0, and that answer is unchanged. A probe of every public partial API on the three fixtures, raw and in JP2, and on their truncated, damaged and malformed-marker neighbours gave the same answer before and after, apart from the route name. |
| `part1-reduced-reversible-mct`, `part1-reduced-irreversible-mct`, `part1-reduced-heterogeneous-irreversible` and `part1-reduced-roi-irreversible` (R19) | Classic Part 1 Profile-0 P0.14 component zero at reduction two, and P0.04, P0.05 and P0.06 component zero at reduction three | The admission predicates of the P0.14 and P0.04 shapes are kept, and the domain adapter, route `general-part1-domain-adapter`, returns the same samples, `ImageInfo`, component descriptors and caller-owned output in both component domains; the general Part 1 path returns P0.05's. A codestream of P0.04's admitted shape whose image and tile are 131,200 samples square, more than the general path's 256 Mi decoded samples per request, is still refused as an `Unsupported` marker segment with unchanged descriptions, but the detail now names that bound instead of the retired route's precinct-state limit. P0.06's request returns different samples with the same `ImageInfo` and component descriptors. The route reconstructed ROI coefficients with the reconstruction parameter zero and the general path uses one half, both permitted (ISO/IEC 15444-1:2024 E.1.1.2, equation E-6, PDF page 130, and H.1, steps 3 and 4, PDF page 156, retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`); the general path with the parameter at zero reproduces the route's samples on its fixture and every neighbour the route served. Against the Part 4 reference, Class 0 P0.06 now compares at peak error 28 and MSE 46.6543, where the route gave 27 and 50.1348; the limits are 109 and 743. A probe of every public partial API on the four fixtures, raw and in JP2, and on their truncated, damaged and malformed-marker neighbours gave the same answer before and after apart from these and the route name. |
| `jp2-high-precision-greyscale` and `jp2-sycc-420` (R2 and R3) | No Part 4 point for R2; for R3, Annex G JP2 file 3 rendered | The general presentation returns the same samples, `ImageInfo`, component descriptors and caller-owned output for every file the routes rendered, in both layouts, and refuses component descriptors as they did. Annex G JP2 file 3 moves to route `general-part1` and stays bit-identical. Rendered decodes that the owned baseline route serves, and `decode_rendered_partial`, are unchanged. One outcome changes: a direct unsigned 8-bit JP2 sYCC 4:2:0 file coded with the irreversible 9/7 transform, which R3 admitted, failed with `InternalInvariant` unless its image was a single sample, as C ABI status `EMUELLA_J2K_STATUS_INTERNAL` and Python `InternalError`; it now renders through the general presentation, into owned and caller-owned output, as any subsampled sYCC file does. The HTJ2K workspace entry points still decline the greyscale files with `Ok(None)`. A probe of the Rust rendered APIs on 162 project-authored inputs, and of `decode_htj2k_with_workspace`, the C ABI and Python rendered calls on 138 of them, covering the routes' fixtures, their truncated and damaged copies and their admission neighbours, gave the same answer before and after apart from these files and the route name. |
| `jp2-presentation` (R1) | No Part 4 point | The general presentation returns the same samples, `ImageInfo`, component descriptors and caller-owned output for every file the route rendered, in both layouts, and refuses component descriptors as it did. A request whose palette index falls outside the table already fell to the general presentation, which refuses it with the same `Unsupported` detail. The route's admission is kept: inspection support, the rendered-projection refusals and the expanded-output bound are unchanged, and a rendered request that it admits goes to the general presentation, route `general-part1`, at the route's place in route order. One outcome changes: a file of the profile whose packet data is damaged so that the route's reconstruction ran out of input, which the route refused as `TruncatedInput`, is now refused as `InvalidInput` with the general path's detail. Its C ABI status, `EMUELLA_J2K_STATUS_INVALID_INPUT`, and Python exception, `InvalidInputError`, are unchanged, and caller storage stays unwritten. A probe of the Rust rendered, component, shape, caller-owned, partial and HTJ2K workspace APIs, the C ABI container decoder and Python `Decoder` on 21,626 project-authored inputs, the route's fixtures and test vectors with their truncated and byte-flipped copies and damaged palette, component mapping and channel definition boxes, gave the same answer before and after apart from this file and the route name. |
| `compatibility-crop` (R22) | No Part 4 point | The general Part 1 path serves every request the crop served, with the same samples and `ImageInfo`. On classic Part 1 input, raw and in JP2, the component descriptors and caller-owned output are also the same. On HTJ2K and JPH input the component descriptors now carry `source_component`, which the crop left empty, and `decode_partial_component_info` now returns them where it refused while the decode succeeded; the owner accepted this change. Some requests that the crop or the routes before it refused now succeed: a JPH file that inspection reports as supported and that the HTJ2K routes render as its components is admitted by the general path for the partial requests they decline, as its raw codestream is, so its quality-layer limits, reductions, codestream-domain requests and high-bit-depth components decode; a region or component request is bounded by its own output, where the crop also checked its full-image decode against the request's `max_output_samples`; and a damaged HTJ2K codestream decodes when the damage lies outside the selected components, because the general path decodes only those. Requests that still fail may report a different `Unsupported` detail, or, for damaged HTJ2K data, `InvalidInput` with the general path's detail where the crop or the routes before it reported `Unsupported` or another `InvalidInput` detail; caller storage stays unwritten. A request whose tile or components do not fit the image keeps its `InvalidParameter` refusal, and a JPH file that inspection reports as unsupported, such as one wrapping a native component-grid codestream, keeps its partial refusals. A probe of `decode_partial`, `decode_partial_info`, `decode_partial_component_info`, `decode_partial_into` and its workspace variant on 259 project-authored inputs, 37 classic Part 1, HTJ2K, JP2 and JPH fixtures that include the crop's own and their admission neighbours, with their truncated, byte-flipped and EOC-less copies, under 24 requests each, gave the same answer before and after apart from these and the route name. |
| `part1-selective` (R20), the direct planar whole-image write (R12), the prepared items (R23) and the bounded sYCC rendered partial's prepared reconstruction (R4) | No Part 4 point beyond P0.09's structure; the RarePlanes streams of the local realistic-input probe | `decode_partial`, its descriptions and caller-owned variants, planar `decode_into` and `decode_component_info`, `prepare_part1_decode`, `prepare_part1_decode_from_source`, `Part1SourceIndex::prepare`, `execute_prepared_part1_decode` and the plain and indexed C ABI decoders now decode on the general Part 1 path, with every public item, C ABI symbol and layout kept. Requests that they refused and the general path serves now succeed: planar whole-image and partial writes and component descriptions of single-tile inputs with a non-zero image origin; layer-limited reversible-MCT requests (decision 12); multi-tile requests that do not read a damaged tile, which `decode_partial_component_info` refused as `TruncatedInput` (decision 13); and, through the prepared items and the C ABI decoders, inputs outside the direct selective profile, quality-layer limits, reduced, tiled and spatial multi-tile requests, reduced and layer-limited reversible-MCT regions and codestream-domain requests. A prepared item reads packet data when it executes, so damaged packet data and source read errors that preparation refused are now reported by `execute_prepared_part1_decode`, through the C ABI by the decode call, with caller storage unwritten. `Part1DecodeWork` from the prepared items counts the general path's work (#243). Decision 19 keeps two descriptions: the source-backed items describe colour model `Unknown` (Q5), and a one-component region of the native multi-tile greyscale profile is described as `Grayscale` (Q6). `decode_rendered_partial` and its siblings keep R4's admission and refusals and return the same samples and descriptors from a general Part 1 window and the general presentation's hold and conversion; `decode_rendered_partial_info` no longer prepares packets, so a file of the profile whose packet data is damaged may now be described where it was refused, and decoding it still fails without touching caller storage. The general path's windowed synthesis now applies while its window storage is at most half of the tile-component plane, or twice the plane up to 512 Ki samples, where it was an eighth; a reduced request's coefficient planes span only the retained resolution; and `Part1DecodeWorkspace` keeps the general path's coefficient planes and thread scratch between `execute_prepared_part1_decode` and `decode_partial_into_with_workspace` calls, for source-index requests too, so its capacity accessors and the C ABI workspace fields (decision 9) report the general path's retained plane and scratch rather than the retired engine's; under `parallel` the retained bytes can grow on a later call that runs on more threads, within the general path's 64 MiB bound. A source index is built on the general header scan and admission, so a codestream the general path refuses is refused at construction. A source-backed request reads the whole payload of each tile it needs, where the retired engine read only the selected packets, and a request prepared from a source without an index scans the headers again. Samples are unchanged. The prepared engine's code was deleted when R11 retired. Images with a component above 64 Mi samples, which these requests first lost when they moved, keep the retired engine's bounds: a partial or prepared request is bounded to 256 Mi output samples, each selected component counting the window on the reference grid, and the planar whole-image write to 256 Mi samples, while `decode`, and the caller-owned writes that the direct route did not serve, stay bounded to components of 64 Mi samples. Within 256 Mi samples, requests on such images that the retired engine's own built-in limits refused now succeed, as additive success: (a) windows on a tile-component above 16 Mi samples, irreversible or otherwise served only by a whole decode; (b) windows on subsampled images of more than 256 Mi samples in total; (c) reversible-MCT windows, and planar whole-image writes, above the engine's built-in staging memory limit; (d) `decode_partial`, `decode_partial_into` and `prepare_part1_decode` of a whole component of 64 Mi to 256 Mi samples, with or without a region, and of a window above 64 Mi samples, which only the source-backed items served; (e) reduced requests for a whole component, HTJ2K included, whose reduced output is within the bound; windows of multi-tile images through the in-memory items, where only the source-backed items served them, and windows of images in constructs that only the general path decodes, such as HTJ2K tiles, more than four components or subsampled tiles; and planar whole-image writes of large tiles without declared precincts. A limit the caller sets in `DecodeLimits` is still refused at its value. `inspect` reports some of these images as supported where it named the component bound. A source-backed request without an index neither reads nor checks the packet lengths (PLT) of tiles that its region does not touch. |
| `owned-baseline` (R11), with its layer-limited and region-selected forms, the latter reported as `part1-selective` | C0 P0.01, P0.02, P0.11, P0.12 and P0.16; C1 the same points with P0.09 and P0.14; Class 1HF `hifi_p1_02`; Annex G JP2 files 1 and 4 rendered; the RarePlanes streams of the local realistic-input probe | `decode`, `decode_into`, `decode_shape`, `decode_component_info`, `decode_partial` and its siblings now decode these inputs on the general Part 1 path, route `general-part1`, with every public item, C ABI symbol and layout kept and equal samples, `ImageInfo`, component descriptors and caller-owned output, with one corrected defect. **Corrected samples:** for a whole-image planar component request of a 9/7 codestream with a subsampled component and no component transform, the route returned planes of the image's dimensions, which the request's own component descriptors contradicted, and `decode_into` wrote wrong samples or refused; each plane now has its descriptor's dimensions and holds the samples that `decode_partial` already returned for the same request. **Additive success:** whole, identity and component requests, in both layouts, of images with an odd origin; layer-limited requests of subsampled images; `decode_component_info` for planar component requests on equal component grids; rendered `decode_into` and `decode_into_with_workspace` of three-component codestreams without a component transform, which `decode` already rendered; and partial and rendered requests of the codestreams that the next sentence names. The route decoded some codestreams whose headers contradict Part 1 without changing the decode, and the general path now admits them too: Part 2 capabilities flagged in SIZ (ISO/IEC 15444-1:2024 A.5.1) over a codestream that is otherwise of the route's profiles, a component transform flagged for a one-component image, and the reversible transform over components 0 to 2 of unequal precision up to 16 bits. `Part1SourceIndex`, `prepare_part1_decode_from_source` and `SourceDecoder` admit the same codestreams. **`decode_shape`** now refuses requests that it described although every decode refused them: rendered requests of raw two- and four-component codestreams, and interleaved and rendered whole-image requests of images with a component above 64 Mi samples. **Refusals:** a region outside the image is `InvalidParameter` naming `region` where most such requests reported `Unsupported`, and a few requests change the other way, each with the C ABI status and Python exception of its error; damaged packet data that the route reported as `TruncatedInput` may be `InvalidInput`, with the same C ABI status and Python exception; `decode_into` of a rendered two- or four-component codestream is `Unsupported` with `ColorModel` where it was `InvalidParameter`; a source index of a codestream with a PLM marker segment in a tile-part header, which ISO/IEC 15444-1:2024 A.7.2 confines to the main header, is refused as `InvalidInput`, as every in-memory decode of it already was; and an `Unsupported` refusal may name another feature. Caller storage stays unwritten by a component request that fails. `decode_into_with_workspace` keeps the general path's coefficient planes and scratch in its workspace for component requests. With the route, the prepared engine and the owned decoders of `emuella-j2k-codestream` and `emuella-j2k-core` are deleted, with the core crate's `decode_native_d2_profiled`, `execute_prepared_part1_decode_into_with_workspace` and the `whole_image_full_resolution_work` field of its work plan; the facade, the C ABI and the Python binding never exposed them. |
| `ht-lossy-full`, `ht-lossless-native` and `ht-lossy-partial` (R7, R8 and R14) | DS0 Class 0 `ds0_ht_01_b11`, `ds0_ht_11_b10`, `ds0_ht_12_b11` and `ds0_ht_16_b11` (R8); no Part 4 point for R7 or R14; the RarePlanes streams of the local realistic-input probe (R8) | `decode`, `decode_into`, `decode_shape`, `decode_component_info`, `decode_htj2k_with_workspace`, `decode_partial` and its siblings now decode every HTJ2K input on the general Part 1 path, route `general-part1`, with every public item, C ABI symbol and layout kept, and equal samples, `ImageInfo`, component descriptors and caller-owned output for every request the routes served, R8's parallel decodes included, with two corrected defects. **Corrected answers:** a component subset of a three-component image that R8 served, through `decode` and `decode_with_route`, returned every component (emuella-j2k#219); it now returns the selected components, and `decode_into` writes them into storage sized for the subset where it refused (settled decision 11). On a codestream with the reversible component transform whose transformed components hold more than 256 Mi samples together, a subset is refused instead, with `Unsupported` naming the general path's bound of 256 Mi decoded samples per request, even when the subset itself is smaller, since undoing the transform needs every transformed component; R8 returned every component there (settled decision 32, and **Large images** below). R8's component descriptors placed every component at zero on an image whose origin is not zero; they now carry the component's origin on its grid, as `decode_component_info` and the general path already did; samples and `ImageInfo` are unchanged (settled decision 20). **Additive success:** `decode_component_info` for the requests that R7 and R8 served; component subsets and rendered output of R7's JPH files, which R7 refused; component subsets through `decode_htj2k_with_workspace`, and its rendered output of 8-bit unsigned lossy images; and the windows, reductions and descriptions of lossy HT JPH and JP2 files that R14 refused. **Large images:** R8 decoded the whole image of a single-tile lossless codestream with a component above 64 Mi samples at any size, since it checked `DecodeLimits::max_output_samples` only when a caller lowered it. The general path keeps that admission for whole-image requests up to its built-in bound of 256 Mi samples per request, within the request's `DecodeLimits` (settled decision 10). The owner accepted refusal of the requests that R8 served above that bound (settled decisions 31 and 32): a whole-image request of such a codestream that returns more than 256 Mi samples, refused as `LimitExceeded` on `max_output_samples` for rendered output under the default `DecodeLimits`, and as `Unsupported` naming the bound for component output and for rendered output under a raised limit; and the component subsets above. `decode`, `decode_with_route`, `decode_htj2k_with_workspace`, `decode_into` and `decode_into_with_workspace` refuse each before any sample storage is allocated, leaving caller storage unwritten, and `decode_shape`, which described the component requests, now refuses them, as `decode_component_info` does. Whole-image requests within the bound, and windows and reductions of these images, keep their answers, and a subset within the bound, or of a codestream without the transform, decodes to the subset. **Refusals:** a request that still fails may report a different `Unsupported` detail or feature; a component selection outside a JPH file's components is now `InvalidParameter`, as it already was for raw codestreams; and the HTJ2K workspace entry still declines with `Ok(None)` what R7 and R8 never served, and still refuses rendered output of samples above 8 bits or signed. `Part1DecodeWorkspace::set_lossy_ht_spatial_region_memory_limit` and its accessor are kept but bound nothing, and the workspace now retains the general path's coefficient planes and scratch for these windows, so its retained bytes may grow on a later call within the general path's 64 MiB bound. A probe of every public full and partial API on the routes' project-authored fixtures, their general-path neighbours, the Part 4 HTJ2K inputs and the local RarePlanes streams gave the same answer before and after apart from these and the route name. With the routes, the native HT decoders of `emuella-j2k-codestream`, `emuella-j2k-ht` and `emuella-j2k-core` are deleted, with the codestream crate's experimental `ht_indexed` module, its lossy HT spatial-region workspace and its HT decode workspace; the facade, the C ABI and the Python binding never exposed them. `Htj2kDecodeWorkspace` is kept and holds nothing, so its `coefficient_len` and `scratch_len` return zero, as they already did once the routes retired; the HT set decoder of `emuella-j2k-ht`, which the general path uses, is unchanged. |

A general Part 1 region or tile request is bounded by the decomposition
levels of the tiles it reads rather than of every tile. A region or tile
selection of a codestream whose tiles differ in decomposition levels, at a
reduction beyond the levels of a tile it does not read, was refused with
`Unsupported` and `PartialDecodeMode` and now decodes through every partial
entry point that reaches the general path, such as `decode_partial`, its
target and component information, `decode_partial_into` and
`SourceDecoder`. This is additive success: no
request that succeeded changes its output. Such a request that still fails,
because its projection at that reduction holds no sample of a selected
component, now returns `InvalidParameter` where it returned `Unsupported`,
and the C ABI status and Python exception follow that error. A region equal
to the whole image, like the whole-image request, is still bounded by every
tile.

`decode_rendered_partial` and its siblings serve every input that `decode`
renders whole through the general presentation, raw codestreams that need
ISO/IEC 15444-2 included. R4 bounded them to a region, at full resolution and
from every quality layer, of an unmarked Profile-0 JP2 file in one tile with
8-bit 4:2:0 sYCC colour and reversible coding. What they serve now beyond that
is additive success: other colours, palettes, channel definitions, precisions
and samplings; ICC profiles, with the options of the whole image; JPH files and
raw codestreams; irreversible coding and several tiles; and tile selections,
reductions and quality-layer limits. Every request that succeeded gives the same
samples and descriptors as before. At full resolution each part is the same part
of the whole render. The C ABI and the Python binding serve the same parts, with
the same ICC options. See
[parts of an image](jp2-presentation.md#parts-of-an-image).

With its last native branch retired, `prepare_htj2k_reduced_component_decode`
in `emuella-j2k-codestream` admits only codestream-domain shapes, which the
domain adapter serves. Its owned decode, `decode_htj2k_reduced_component_owned`
and `decode_htj2k_reduced_component_owned_with_workspace`, and
`Htj2kReducedComponentAdmission::into_native` returned `None` or the
admission's refusal for every input, served no request and are removed. The
facade, the C ABI and the Python binding never exposed them, and every public
decode answer on their former fixtures is unchanged.
