# JP2 mapped presentation

This page describes two rendered presentations of JP2 palette, component
mapping and channel definition metadata: the bounded unsigned 8-bit route
below, and the [general presentation](#general-presentation) that serves
codestreams only the general Part 1 path decodes, in JP2 and JPH files.

Full `decode`, `decode_shape`, `decode_into` and `decode_into_with_workspace`
accept a bounded unsigned 8-bit JP2 presentation in `DecodeMode::Rendered`.
Palette expansion, direct and palette component mappings, mixed mappings and
channel definitions produce greyscale, RGB or straight RGBA samples. These are
general metadata operations: source indices, palette columns and logical
channel order are resolved from the input, without recognising fixture bytes.
No public struct or function signature changes are required.

## Admission and output

The codestream must satisfy the [independent native-plane contract](native-planes.md):
classic Part 1, one tile/part, one LRCP layer, zero decompositions, no MCT,
1–4 unsigned 8-bit unit-sampled components and zero origins. Its complete marker,
block, quantisation and resource bounds apply. In particular, native samples
are limited to 16 Mi in total, each image axis to 32,768 and total code-blocks
to 1,048,576. Existing reconstruction is reused without widening that profile.

| Presentation field | Admitted interpretation |
|---|---|
| Container | One JP2 codestream, matching `ihdr`/SIZ |
| Colour | Exactly one enumerated greyscale or sRGB `colr` |
| Palette | 1–1024 rows, 1–255 columns, every column unsigned 8-bit |
| Mapping | At most four logical channels; direct, palette or mixed; repeated native sources and palette columns allowed |
| Channel definitions | Colour associations select grey or R/G/B order; redundant descriptions of the same channel are allowed |
| Opacity | Exactly one whole-image straight channel (`Typ=1`, `Asoc=0`), or none; direct or palette source |
| Output | Unsigned 8-bit greyscale, RGB or RGBA, planar or interleaved, at most 16 Mi expanded samples |
| Requests | All rendered channels, full image and resolution, no quality-layer limit |

`pclr` and `cmap` occur together, including direct-only mappings whose palette
is unused. With no mapping box, native component order establishes logical
channels. Mapping records establish logical channel order independently of
native component order. A `cdef` then assigns those logical channels to display
roles. It must cover all logical channels and required colours; default ordered
colour-only channels omit it. One channel may supply more than one colour.
Distinct channels cannot claim the same defined role. A redundant unspecified
description adds no role and cannot justify a `cdef` for default ordered
colour-only channels. Whole-image and colour-specific opacity assignments
cannot conflict. Straight and premultiplied opacity with association 65535
have no colour association and do not conflict with each other; their
presentation remains unsupported.

RGB is emitted in R/G/B order. With opacity, the output is always R/G/B/A and
`ColorModel::Rgba`; greyscale is repeated into R/G/B. Alpha values are preserved
without premultiplication, unpremultiplication or background compositing.
Nonzero colour samples beneath alpha zero are retained. Rendered component
descriptors use output order, the full unit-sampled image grid and
`source_component: None`, including directly mapped channels.

The crate-private `jp2_presentation::Plan` borrows palette bytes and holds the
resolved source/column/role assignments. Inspection support, shape discovery and
owned decoding use the same admission logic. `Metadata::image` retains its
existing native header summary, including native component count; use
`decode_shape` for the resolved rendered count and colour model. Its
`colour_channels` and `output_components` include alpha for RGBA, consistently
with the existing public shape convention. Shape discovery does not reconstruct
samples and therefore cannot detect a bad packet or an out-of-table index.

Reconstruction and projection complete in private owned buffers before either
caller-owned adapter copies anything. Both layouts preserve row padding and
trailing storage, and caller target layout governs over the layout option.
The 16 Mi expanded-output preflight is independent of the native sample bound
and runs before packet reconstruction or image-sample allocation. Temporary
native, projected and interleaved buffers remain separate bounded allocations;
the output bound is not a claim that peak memory equals output size.

## Errors and neighbouring contracts

Structural errors remain `InvalidInput` (or `TruncatedInput` for incomplete
input): invalid box lengths, absent palette/map dependencies, invalid selectors,
nonzero direct `PCOL`, incomplete definitions, conflicting roles/opacity and
invalid colour associations. Signed resulting greyscale/sRGB channels in
optional mapped/channel-defined metadata are invalid; signed opacity is invalid
under the existing parser contract. Unsigned higher precision and otherwise
valid unsupported mechanisms return `Unsupported`.

This resulting-channel validation deliberately applies at the optional
presentation boundary. It does not tighten the pre-existing direct/native
container-admission contract: direct signed JP2 without optional presentation
remains inspectable with its previous rendered rejection, because enumerated
greyscale and sRGB carry unsigned channel values only. Signed native palette
indices can still describe unsigned resulting channels, but lie outside this
package's native profile. Native component decode never applies mapping,
channel ordering, palette expansion or alpha; existing native support outside
the new envelope is unchanged.

No palette-index recovery rule is assumed. A decoded index outside `[0, NE)`
returns `Unsupported` with an indeterminate-palette diagnostic. It is neither
clamped nor substituted, and is not labelled a normative malformed-sample
condition. Native access remains available; caller bytes are unchanged.

ICC, sYCC with optional presentation, premultiplied or colour-specific alpha,
unknown/unassociated channel semantics, additional mapped channels, higher
precision, resampling, registration, rendered partial/reduced output,
JPH/HT presentation and multiple codestreams remain outside this route.
Additional colour descriptions are conservatively unsupported; the first
`colr` is never replaced by a later supported description. Unused palette
columns also remain subject to the U8 table restriction. Existing direct
high-precision greyscale, direct sYCC, JPH/HT and native-grid routes retain their
separate boundaries. This is not general JP2 conformance or encoder expansion.
The general presentation below serves some of these inputs once every
established route has declined them.

## General presentation

A rendered request that every established route declines as unsupported is
served by the crate-private `general_presentation` module when the input is a
raw J2K or HTJ2K codestream, a JP2 file, or a JPH file (ISO/IEC 15444-15:2019
Annex D) whose codestream the [general Part 1 path](general-part1-decode.md)
admits. A JP2 file may carry a Part 1 or an HTJ2K codestream; a JPH file
carries an HTJ2K codestream (D.5). `decode_with_route` reports
`DecodeRoute::GeneralPart1`. The established routes, their admission and their
outputs are unchanged, and the bounded route above and the native HTJ2K routes
keep every input they admit. `decode`, `decode_shape`, `decode_into` and
`decode_into_with_workspace` share one resolution, and inspection reports
`Supported` for a JP2 or JPH file that only this presentation renders.

| Aspect | General presentation |
|---|---|
| Raw codestream | One component renders as greyscale and three as RGB; other counts are `Unsupported` (`ColorModel`) |
| Colour | The first `colr` governs (I.5.3.3); enumerated greyscale, sRGB or sYCC (Table I.10). sYCC renders as sRGB; restricted ICC, other enumerated values, any-ICC (`METH` 3) and parameterised (`METH` 5) specifications, and a JPH file without `colr` (D.2) are `Unsupported` (`ColorModel`) |
| Components | Any count and precision the general path admits, including JP2 files whose components differ (`ihdr` with `bpcc`); signed values only on raw codestreams, palette indices and auxiliary channels; component mode decodes JP2 codestream components as on a raw codestream |
| Palette | Any table the container admits; columns of 1–32 bits render, wider columns are `Unsupported` |
| Channels | Mapping and definitions select colour order; auxiliary channels (`Typ` 65535) are left out. Several channels of one colour (D.6.2) are `Unsupported` (`ContainerBox`), and an application-defined colour (`Typ` 3, D.6.3) is `Unsupported` (`ColorModel`) |
| Opacity | One channel for the whole image, or one shared identically by every colour: `Rgba`, or `RgbaPremultiplied` for `Typ` 2 |
| Samples | Each channel in its own format: one byte up to 8 bits, otherwise little-endian whole bytes, sign-extended; values as stored, except converted sYCC colours |
| Grid | Unit-sampled channels, or for sYCC subsampled channels [held on the image grid](#subsampled-sycc); zero or absent component registration (A.9.1) |
| Layout | Planar for any formats; interleaved and caller-owned output need one format across the channels |
| Limits | The caller's `max_output_samples` bounds width × height × the larger of the codestream component count and the rendered channel count, before reconstruction; output planes are reserved fallibly |

Values are returned as decoded or as the palette stores them: no level shift,
premultiplication or unpremultiplication is applied, premultiplied opacity is
labelled rather than resolved, and sYCC is the only colour conversion. `decode_shape`
describes the first channel's format; `Image::component_info` gives each
channel's. With formats that differ, interleaved output and caller-owned
targets return `Unsupported` (`ComponentLayout`) before any caller byte is
written.

### sYCC

A file whose first `colr` enumerates sYCC (`EnumCS` 18) renders as sRGB, `Rgb`
or `Rgba`, with colours 1 to 3 as Y, Cb and Cr after any mapping and channel
definitions (Table I.18). Each value of `B` bits is first scaled to the
colourspace's range, `Lmin` 0 to `Lmax` 255 (Table I.10, PDF page 173), so
8-bit channels are used as stored. Chroma is centred on 128, and R, G and B
follow with the coefficients of the inverse irreversible component transform
(G.3, Equations G-12 to G-14, PDF page 155), as on the bounded 4:2:0 route
above. The colours share the precision of the widest of the three channels:
each is scaled to it, rounded to nearest with halves upwards, and clipped. At
8 bits the result equals the bounded route's sample for sample. Opacity keeps
its stored format. Premultiplied opacity returns `Unsupported`
(`ContainerBox`), since its colours would need resolving before conversion.
The corpus holds neither IEC 61966-2-1 nor its amendment, so this projection
generalises the bounded route rather than reproducing the amendment's text.
Above 8 bits it keeps that literal map: values are scaled to 0 to 255 before
chroma is centred on 128. No locked comparison exercises sYCC above 8 bits, so
that precision is covered by the synthetic vectors only.

#### Subsampled sYCC

The sYCC conversion needs Y, Cb and Cr at every image sample, so subsampled
components (A.5.1) are upsampled onto the image grid first. ISO/IEC 15444-4:2024
G.3 (PDF page 47) calls for this upsampling but leaves the method outside its
scope. This presentation uses sample and hold, as the bounded 4:2:0 route does:
the image sample at reference grid point `x` takes the component sample at
`floor(x / XRsiz)`, and likewise vertically. When the image origin falls
between component samples, the leading grid points precede every component
sample and take the first one. Opacity and other rendered channels of the
file are held the same way. Other colourspaces keep subsampled channels
`Unsupported` (`ComponentLayout`), and component mode returns every component
on its own grid.

### Restricted ICC

A restricted ICC specification (`METH` 2) is not rendered, and its file keeps
`Unsupported` support. Part 1 cites the ICC profile format without reproducing
it. Its informative J.8 (PDF pages 201 to 205) gives the arithmetic for
monochrome and three-component matrix-based profiles: the curve and matrix
tags of Table J.19, the gamma and table forms of `curveType`, the
`s15Fixed16` matrix entries, and the conversion to sRGB. It does not give the
profile header offsets, the tag table layout, the `curveType` and `XYZType`
byte layouts, or the tags each profile class requires. Reading a profile
safely needs ISO 15076-1, which the corpus does not hold, so ICC
presentation waits on that specification. Component mode decodes such files.

### Signed channels

Enumerated greyscale, sRGB and sYCC carry unsigned channel values only
(I.5.3.3, Table I.10, PDF page 173), and the ICC method expects unsigned
input. The container's resulting-channel validation above
still applies, so signed colour and opacity channels in mapped or
channel-defined greyscale and sRGB files remain `InvalidInput`; a signed
component rendered directly without those boxes returns `Unsupported`
(`ColorModel`), as does any signed sYCC colour channel. Signed palette
indices and signed auxiliary channels are
admitted, and raw codestreams, which carry no colour specification, render
signed components as stored. Opacity with no colour association, colour-specific
opacity that differs between colours and out-of-table palette indices return
`Unsupported` (`ContainerBox`). Subsampled channels outside sYCC and nonzero
component registration return `Unsupported` (`ComponentLayout`). Multiple
codestreams, ICC presentation, and rendered partial or reduced output remain
unsupported.

### JPH

JPH presentation follows JP2 presentation (15444-15 D.1), with these
differences in Annex D. A JPH file whose header flags an unknown colourspace
may omit `colr` (D.2); its colourspace is then unspecified, so rendered
requests return `Unsupported` (`ColorModel`) and component mode decodes the
file. `METH` 3 admits any ICC profile and `METH` 5 a parameterised colourspace
(D.4); neither is rendered. Channel definitions may give one colour to several
channels and may name an application-defined colour (D.6.2 and D.6.3); neither
is rendered. At most one opacity channel, associated with the whole image, is
admitted (D.6.1), which the general presentation already renders. A JPH file
that the native HTJ2K routes decode keeps its native route; the general
presentation serves only JPH files those routes decline. A JP2 or JPH file
wrapping a codestream of the native HTJ2K component-grid profile keeps that
profile's `Unsupported` (`InputFormat`) refusal, since the profile decodes only
a raw codestream.

Classifying a JP2 or JPH file whose codestream the general path admits changes
some reported refusals. A JPH file without `colr` reports `ColorModel` rather
than a refusal of other header boxes. Component-mode partial requests for a
wrapped HTJ2K codestream that only the general path admits decode there, as
[component mode](#component-mode) describes; rendered partial requests stay
`Unsupported`, and `decode_rendered_partial` and
`decode_rendered_partial_info` report the same feature. A JPH file whose
components differ in precision or signedness, for which inspection reports no
single image description, has its component selection validated against the
codestream's SIZ, as a JP2 file's is. Such a file was refused before with
`Unsupported` (`ComponentLayout`); its component requests now decode as
[component mode](#component-mode) describes, and a selection outside the SIZ
component count is `InvalidParameter`. Rendered requests for it stay
`Unsupported`, though the reported feature may now be that of a later
refusal rather than `ComponentLayout`.

### Resolution

`ContainerInfo::resolution` reports the Resolution box (`res `, I.5.3.7, PDF
pages 178 to 180) of a JP2 or JPH header as stored: the capture (`resc`) and
default display (`resd`) grid resolutions, each as vertical and horizontal
numerator, denominator and exponent, in reference grid points per metre. The
container parser already validates the box, so a malformed one fails
inspection as before. Rendering does not depend on it, and no aspect
correction or display scaling is applied.

### Component mode

A component-mode request for a JP2 or JPH file that every established route
declines decodes the file's codestream on the general path, with the same
results as the raw codestream: `DecodeRoute::GeneralPart1`, native components
in their own formats, subsets in requested order, and `decode_shape`,
`decode_component_info`, `decode_into` and `decode_into_with_workspace`
agreeing. This includes files whose components differ in precision or
signedness, for which inspection reports no single image description, and
files whose colour specification the presentation does not render. Inspection
still reports support for rendering, so such a file can be `Unsupported` while
its components decode. A full-image request with a quality-layer limit is
served there too. Partial requests try the established partial routes first;
the full-decode-then-crop compatibility route does not use this component
path, so a request that they decline, for a file whose codestream the general
path admits, decodes on the general path as the codestream's request does:
regions, tiles, reductions, component and layer selections, both component
domains, caller-owned targets, `IncrementalDecoder` and partial work plans
agree with `decode_partial`. The file's presentation boxes do not apply to
these component requests, and rendered partial requests stay refused.

### Annex G qualification

The rendered-pixel Layer 2 journey ([testing](testing.md#rendered-annex-g-comparison))
compares rendered output with the locked ISO/IEC 15444-4:2024 Annex G
references at the Table G.1 limits. The claims are:

- JP2 files 1, 2, 3, 4, 6 and 9 render within their limits. File 3 takes the
  bounded 4:2:0 route, files 1 and 4 the established profile-scoped route
  (`DecodeRoute::ProfileScoped`), and files 2, 6 and 9 the general
  presentation.
- JPH files 1, 2, 3, 4, 6 and 9 render within the limits of the matching JP2
  files through the general presentation, at the variant the codec's lowest
  `M_MAGB` claim (26) selects. Files 1, 2, 3, 4 and 6 also render within those
  limits at every lower `B_MAGB` variant the catalogue lists.
- The five JPH file 10 components, after the inverse component transform the
  codestream signals, equal their PGM references exactly through component
  mode at the `B_MAGB` 12 variant that claim selects.
- The `B_MAGB` 11 variants of JPH files 9 and 10 do not meet their limits:
  file 9 renders with peak error 54, and file 10 components 0 to 3 with peak
  errors 2, 2, 2 and 1 (component 4 is exact). Both are lossy transcodes. In
  each, the code-blocks with 12 magnitude bit-planes code bit-plane 0 only in
  HT SigProp and MagRef passes, so that their Cleanup magnitudes stay below
  2^11 (ISO/IEC 15444-15 8.7.3). Decoded beside the `B_MAGB` 12 variant, every
  coefficient that differs has magnitude 1 there and 0 here. None of them has
  a propagation neighbour that is significant after Cleanup, and none has a
  scan-causal neighbour that becomes significant in SigProp (7.4), so their
  SigProp passes cannot code them. The catalogue records the lower variants'
  limits as provisional. Revising these two is a contract matter for
  `emuella-testdata`, and the codec makes no claim for JPH files 9 and 10 at
  `M_MAGB` 11.
- JP2 and JPH files 5, 7 and 8 need restricted ICC presentation, which waits
  on ICC.1. The lock records them as blocked, and the codec must refuse each
  with `Unsupported` (`ColorModel`).

The pull request that changes a claim records the per-case results.

## Independent acceptance evidence

`crates/emuella-j2k-test-support/tests/general_presentation.rs` builds
codestreams with the project's lossless synthetic Part 1 encoder, classic and
HT, and states every expected sample from the encoder input and the authored
palette. It covers JP2 and JPH files with HTJ2K codestreams, JPH files without
a colour specification, shared and application-defined colours, subsampled
sYCC held at zero and odd image origins, resolution boxes, palette columns of
every width class from 1 to 32 bits,
columns above 32 bits, sYCC at 8 bits and at differing precisions with
reordering channel definitions and opacity, signed sYCC, restricted ICC and
unknown colourspaces, component mode for JP2 files with uniform and differing
component formats, mixed direct and palette mappings reordered by channel
definitions, straight, premultiplied, shared and differing opacity, grey with
opacity, auxiliary channels, raw greyscale and RGB at 16, 17 and 32 bits, other
raw component counts, subsampling, output limits, out-of-table indices and
truncated input, with shape, both layouts and caller-owned output for each
rendered case. The bounded route's vectors in
`crates/emuella-j2k-test-support/tests/jp2_presentation.rs` also check its
neighbours that the general presentation now renders.

`crates/emuella-j2k-test-support/tests/jp2_presentation.rs` supplies independently
stated native planes and display vectors. Its varied packets use the authored
native fixture builder and project-owned Tier-1 utility, not the production
image encoder. The literal empty-packet RGBA family invokes no encoder at all:
index 128 selects an explicitly authored nonzero RGB row with alpha zero.
Expected display samples never come from production decode or projection.

The matrix covers odd 5×3 images; native counts 1–4; grey/RGB palettes; first
and last accessible palette rows; 1/256/1024-row tables; 255-column tables; direct-only, palette-only
and mixed mappings; all 24 RGBA source/channel orderings and all six RGB
orderings; independent source and column permutations; repeated sources and
columns; direct/palette alpha at 0, 128 and 255; grey-to-RGBA; redundant and
shared channel definitions; shape, descriptor and pixel parity; both layouts;
padded ordinary/workspace callers; and a supplemental 65×67 multiple-block
image built by the existing project fixture encoder. Negative cases cover structural errors,
unsupported metadata/coding/requests, output preflight and late packet/index
failure with sentinel atomicity. Existing native tests and the canonical suite
cover the neighbouring reconstruction contracts.

Run both scalar and parallel configurations:

```sh
cargo test -p emuella-j2k-test-support --test jp2_presentation --test general_presentation
cargo test -p emuella-j2k-test-support --features emuella-j2k-core/parallel --test jp2_presentation --test general_presentation
```

The [canonical local gate](testing.md#canonical-local-gate) and hosted CI include
the parallel mapped-presentation tests alongside the native-plane tests.

The shared Tier-1 adapter preserves an explicit `MalformedBitstream` variant as
public `InvalidInput`, including the late invalid-MQ fixture. It previously lost
that distinction. Unsupported coding-style/pass variants remain `Unsupported`;
no diagnostic-string matching or blanket entropy-error reclassification is used.
This fixes a known category loss without claiming detection of every possible
malformed bitstream or changing successful native reconstruction.
Locked external qualification remains a separate source-bound regression
journey; public fixtures contain no protected data or external codec output.

Authority: published normative-core ISO/IEC 15444-1:2024 / ITU-T T.800 (V4),
A.9.1 (physical PDF page 62),
I.5.3.3 and Tables I.9–I.11 (physical PDF pages 172–173), I.5.3.4–I.5.3.5 and
Tables I.12–I.15 (pages 174–175), I.5.3.6 and Tables I.16–I.19 (pages 176–178),
reviewed retrieval `34e5d1639b9f121807e620c001893ca9d2c8f977`;
ISO/IEC 15444-15:2019 Annex D (PDF pages 62 to 64), retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`; and ISO/IEC 15444-4:2024 G.3 and
Table G.1, retrieval `725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`.
The implementation, fixtures and explanations are project-authored; none
reproduce standards expression or derive from another codec implementation.
Engineering admission bounds and out-of-table policy are stated separately
from the normative metadata semantics.
