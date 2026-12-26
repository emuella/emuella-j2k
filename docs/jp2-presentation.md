# JP2 mapped presentation

This page describes the rendered presentation of JP2 palette, component
mapping and channel definition metadata: the bounded unsigned 8-bit profile
below, and the [general presentation](#general-presentation) that renders it
and serves codestreams only the general Part 1 path decodes, in JP2 and JPH
files. The profile's own route, `jp2-presentation`, is retired
([retired bounded routes](decoding-profiles.md#retired-bounded-routes)).

Full `decode`, `decode_shape`, `decode_into` and `decode_into_with_workspace`
accept the bounded unsigned 8-bit JP2 presentation in `DecodeMode::Rendered`.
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

The crate-private `jp2_presentation` module keeps the profile's admission,
which resolves the source, column and role assignments. Inspection support,
the rendered-projection refusals and the expanded-output bound use it. A
rendered request that it admits goes to the general presentation at the
retired route's place in route order, so shape discovery, owned and
caller-owned decoding share one resolution, and `decode_with_route` reports
`DecodeRoute::GeneralPart1`. `Metadata::image` retains its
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
precision, resampling, registration, rendered parts and reductions,
JPH/HT presentation and multiple codestreams remain outside this profile.
Additional colour descriptions are conservatively unsupported; the first
`colr` is never replaced by a later supported description. Unused palette
columns also remain subject to the U8 table restriction. The native-grid
admission keeps its separate boundary. This is not general JP2 conformance or
encoder expansion. The general presentation below renders the inputs that
this profile admits.

## General presentation

A rendered request that the decoder's earlier checks leave as unsupported is
served by the crate-private `general_presentation` module when the input is a
raw J2K or HTJ2K codestream, a JP2 file, or a JPH file (ISO/IEC 15444-15:2019
Annex D) whose codestream the [general Part 1 path](general-part1-decode.md)
admits. A JP2 file may carry a Part 1 or an HTJ2K codestream; a JPH file
carries an HTJ2K codestream (D.5). `decode_with_route` reports
`DecodeRoute::GeneralPart1`. The inputs that the retired native HTJ2K routes
admitted keep their outputs. The bounded profile above renders here with the
samples, `ImageInfo`, component descriptors and caller-owned output that its
retired route returned. `decode`, `decode_shape`, `decode_into` and
`decode_into_with_workspace` share one resolution, and inspection reports
`Supported` for a JP2 or JPH file that only this presentation renders.

| Aspect | General presentation |
|---|---|
| Raw codestream | One component renders as greyscale and three as RGB; other counts are `Unsupported` (`ColorModel`) |
| Colour | The first `colr` governs (I.5.3.3); enumerated greyscale, sRGB or sYCC (Table I.10), or a [restricted ICC](#restricted-icc) profile (`METH` 2) of a class Part 1 admits. sYCC and restricted ICC colour render as sRGB; so do the [colour code points](colour-code-points.md) (`METH` 5) of a JPH file, but for the values that page refuses. Other enumerated values, `METH` 5 in a JP2 file, and a JPH file without `colr` (D.2) are `Unsupported`. So are other ICC profiles, unless the caller asks for [any ICC profile](#any-icc-profile) |
| Components | Any count and precision the general path admits, including JP2 files whose components differ (`ihdr` with `bpcc`); signed values only on raw codestreams, palette indices and auxiliary channels; component mode decodes JP2 codestream components as on a raw codestream |
| Palette | Any table the container admits; columns of 1–32 bits render, wider columns are `Unsupported` |
| Channels | Mapping and definitions select colour order; auxiliary channels (`Typ` 65535) are left out. Several channels of one colour (D.6.2) are `Unsupported` (`ContainerBox`), and an application-defined colour (`Typ` 3, D.6.3) is `Unsupported` (`ColorModel`) |
| Opacity | One channel for the whole image, or one shared identically by every colour: `Rgba`, or `RgbaPremultiplied` for `Typ` 2 |
| Samples | Each channel in its own format: one byte up to 8 bits, otherwise little-endian whole bytes, sign-extended; values as stored, except colours converted from sYCC, through an ICC profile or by code points |
| Grid | Unit-sampled channels, or for sYCC and code points with chroma, subsampled channels [held on the image grid](#subsampled-sycc); zero or absent component registration (A.9.1) |
| Layout | Planar for any formats; interleaved and caller-owned output need one format across the channels |
| Limits | The caller's `max_output_samples` bounds width × height × the largest of the codestream component count, the rendered channel count and, with an ICC profile, the number of channels that it converts and any opacity, before reconstruction; output planes are reserved fallibly. Conversion through [any ICC profile](#any-icc-profile) also has a bound on its work |

Values are returned as decoded or as the palette stores them: no level shift,
premultiplication or unpremultiplication is applied, premultiplied opacity is
labelled rather than resolved, and the conversions of sYCC, ICC profiles and
code points are the only colour conversions. `decode_shape`
describes the first channel's format; `Image::component_info` gives each
channel's. With formats that differ, interleaved output and caller-owned
targets return `Unsupported` (`ComponentLayout`) before any caller byte is
written.

### Discovering rendered channels

Use the same options for discovery and decoding. These calls resolve the
output from the presentation plan without reconstructing pixels.

| Request | In memory | On an open `SourceFileDecoder` |
|---|---|---|
| Whole image with `DecodeOptions` in rendered mode | `decode_rendered_description` | `rendered_description` |
| Window, tile, reduction or layer limit with `PartialDecodeOptions` | `decode_rendered_partial_description` | `rendered_partial_description` |

`RenderedDescription.image` gives the output geometry, layout and colour
model. Read `channels` in output order. Each `ComponentInfo` gives that
channel's dimensions, origin, sample precision, signedness and byte order.
All rendered channels have unit separation and `source_component: None`,
including those that came directly from a single component.

| `image.color_model` | Channel order |
|---|---|
| `Grayscale` | Grey |
| `Rgb` | Red, green, blue |
| `Rgba` | Red, green, blue, straight opacity |
| `RgbaPremultiplied` | Red, green and blue already multiplied by opacity, then opacity |

For example, a file may store 12-bit opacity before three 8-bit colours.
A planar RGBA result then describes precisions 8, 8, 8 and 12. A colour
conversion can also change the number and format of colour channels while
keeping opacity at its own precision. Only the first format appears in
`image.sample_format`.

Discovery applies request and output limits. A successful description
still leaves packet damage and out-of-range palette indices for the decoder
to detect. The whole-image API refuses a quality-layer limit. To render the
first layers across the image, use the partial API without a region or tile.

### sYCC

A file whose first `colr` enumerates sYCC (`EnumCS` 18) renders as sRGB, `Rgb`
or `Rgba`, with colours 1 to 3 as Y, Cb and Cr after any mapping and channel
definitions (Table I.18). Each value of `B` bits is first scaled to the
colourspace's range, `Lmin` 0 to `Lmax` 255 (Table I.10, PDF page 173), so
8-bit channels are used as stored. Chroma is centred on 128, and R, G and B
follow with the coefficients of the inverse irreversible component transform
(G.3, Equations G-12 to G-14, PDF page 155).
The colours share the precision of the widest of the three channels:
each is scaled to it, rounded to nearest with halves upwards, and clipped.
Opacity keeps its stored format. Premultiplied opacity returns `Unsupported`
(`ContainerBox`), since its colours would need resolving before conversion.
The corpus holds neither IEC 61966-2-1 nor its amendment, so this projection is
the project's own and does not reproduce the amendment's text.
Above 8 bits it keeps that literal map: values are scaled to 0 to 255 before
chroma is centred on 128. No locked comparison exercises sYCC above 8 bits, so
that precision is covered by the synthetic vectors only.

#### Subsampled sYCC

The sYCC conversion needs Y, Cb and Cr at every image sample, so subsampled
components (A.5.1) are upsampled onto the image grid first. ISO/IEC 15444-4:2024
G.3 (PDF page 47) calls for this upsampling but leaves the method outside its
scope. This presentation uses sample and hold:
the image sample at reference grid point `x` takes the component sample at
`floor(x / XRsiz)`, and likewise vertically. When the image origin falls
between component samples, the leading grid points precede every component
sample and take the first one. Opacity and other rendered channels of the
file are held the same way. Other colourspaces keep subsampled channels
`Unsupported` (`ComponentLayout`), and component mode returns every component
on its own grid.

### Restricted ICC

A JP2 file whose first `colr` specifies `METH` 2 uses the profile's curves
and, for three components, its matrix. Part 1 admits Monochrome and
Three-Component Matrix-Based profiles of the Input and Display classes
(I.3.2, PDF pages 162–163 and I.5.3.3, Table I.9, pages 172–173). JPH
inherits this method (Part 15 D.1 and D.4.1, PDF page 62). Inspection
reports `Supported` for a file this presentation renders.

The crate-private `restricted_icc` reader takes both major versions.
Part 1 refers to ISO 15076-1 and Table I.11 cites the 1998 ICC specification.
For version 4 the authority here is ICC.1:2010 (retrieval
`f5cfea6325d627acd80467b4193ebdde46bf055c`). For version 2 it is
[ICC.1:2001-04](../crates/emuella-j2k-icc/README.md#version-2).

- The size field (7.2, PDF pages 35 to 40) equals the profile's length, which
  covers at least the 128-byte header and the tag count. The profile carries
  the file signature `acsp` and its major version is 2 or 4.
- The device class must be input (`scnr`) or display (`mntr`) and the profile
  connection space (PCS) must be XYZ. The device data may be `GRAY` or any
  recognised three-channel space that the matrix model suits. A **version 2
  display matrix requires `RGB `**. See ICC.1:2001-04 Table 13, 6.3.1.2 and
  6.3.2.2 (PDF pages 23, 29–30 and 32–33), and ICC.1:2010 Table 19, 8.3.3,
  8.4.3 and F.3 (PDF pages 37, 42–44 and 121–122).
- The reader takes the device channels in their colour association order.
  For example, `YCbr` gives its three values directly to the curves tagged
  `rTRC`, `gTRC` and `bTRC`, respectively, with no sYCC conversion first.
  The profile author is responsible for the suitability of the matrix.
- Every tag table entry (7.3, PDF pages 40 to 41) lies within the profile,
  after the tag table, at an offset that is a multiple of four.
- A `GRAY` profile has one `kTRC` tag, and a matrix profile one each of
  `rTRC`, `gTRC`, `bTRC`, `rXYZ`, `gXYZ` and `bXYZ` (8.3.3, 8.3.4, 8.4.3 and
  8.4.4, PDF pages 42 to 44). A missing or repeated tag is refused, so a
  LUT-based profile without these tags is refused. For compatibility the
  reader tolerates missing `desc`, `wtpt` and `cprt` tags, which do not affect
  the conversion below. ICC.1:2010 8.2 (PDF pages 41 to 42) requires them
  for conformance.
- Each tone reproduction curve (TRC) is a `curveType` whose entries fit its
  tag (10.5, PDF pages 63 to 64), or a `parametricCurveType` of function type
  0 to 3 whose parameters fit its tag (10.16, PDF pages 85 to 86), with
  `g > 0` and, for types 1 to 3, `a > 0`, and for type 3, `d >= -b/a`: outside
  these, 10.16 notes that the curve is undefined. Table 65 (PDF page 85) has
  two anomalies as printed. Its function for type 4 adds the parameter `c` to
  the power branch and does not use `e`, which the table lists for that type,
  so type 4 cannot be stated from ICC.1:2010 alone and is refused here. For
  types 1 to 3 it prints the second branch as applying strictly above the
  threshold, which overlaps the first branch and leaves nothing for values
  below. This reader's interpretation is that the second branch applies below
  the threshold (`-b/a`, or `d` for type 3), and the power branch at and
  above it.
- Each colourant tag is an `XYZType` holding one `XYZNumber`, whose values
  are non-negative (10.29, PDF page 94).

For non-RGB matrices the reader also applies two
[writer restrictions](file-writing.md#the-icc-profiles-that-a-jp2-file-may-hold).
Version 2 requires `curveType` (ICC.1:2001-04 6.4.5, 6.4.21 and 6.4.41,
PDF pages 39, 42 and 46). An `A2B0` to `A2B2` tag or, in version 4,
a `D2B0` to `D2B3` tag can take precedence over the matrix (ICC.1:2010
8.10.2, PDF page 47), so these profiles still need the
[general ICC option](#any-icc-profile). For compatibility, the existing
grey and RGB reader still ignores these extra tags and accepts the
parametric curves above in either version.

Each colour channel value of `B` bits is divided by `2^B - 1` and passed
through its TRC: the identity for a `curveType` without entries, `x^γ` for one
entry `γ` (a `u8Fixed8Number`), linear interpolation among two or more
uniformly spaced entries over 0 to 1, or the parametric function; the result
is clipped to 0 to 1. A Three-Component Matrix-Based profile gives PCS XYZ as
the colourant columns weighted by the three results (Annex F.3, PDF page 122),
which become linear sRGB through the matrix of Equation J-7 and are each
clipped to 0 to 1 and encoded by Equation J-8 (J.8.3, informative, PDF pages
201 to 205). A Monochrome profile gives the PCS luminance `Y` of a neutral
(Annex F.2, PDF page 121). Equation J-7 maps the D50 PCS white to R, G and B
within 0.0006 of one another, so the result renders as greyscale: `Y`
encoded by Equation J-8, which is also the greyscale non-linearity of Table
I.10 (`EnumCS` 17). It is `Grayscale`, or `Rgba` with the grey repeated into
R, G and B when the file has opacity. The converted channels share the
unsigned precision of the widest colour channel: each encoded value is scaled
to it, rounded to the nearest integer with halves upwards. Opacity keeps its
stored format. The profile's rendering intent, PCS illuminant, white point
and chromatic adaptation tags are not read, since Equation J-7 already
includes the adaptation from the D50 PCS to sRGB. The arithmetic is
double-precision floating point with the module's own power function, so a
rendered sample does not depend on the platform's mathematics library or on
the `std` feature.

The corpus holds neither IEC 61966-2-1 nor ISO 15076-1, so the conversion is
the one J.8.3 states numerically rather than a reproduction of either. A
profile that fails a check above is not rendered: inspection reports
`Unsupported`, a rendered request returns the decoder's earlier typed
`Unsupported` refusal as before this presentation (`ColorModel` for the
three-component files of the tests), and component mode decodes the file.
Signed colour channels return `Unsupported` (`ColorModel`), since a TRC's
input is an unsigned value divided by its maximum. Premultiplied opacity
returns `Unsupported` (`ContainerBox`), as for sYCC, and subsampled channels
`Unsupported` (`ComponentLayout`). A file with fewer channels than the
profile's colours, or a channel definition associated with a colour beyond
them, keeps the decoder's earlier refusal. So does a file with more channels
than colours and no channel definition box, since nothing says what the
additional channels are; with that box, auxiliary channels are left out.

The profile itself, as the file has it, comes from
[`read_file_icc_profiles`](file-writing.md#reading-icc-profiles).

### Any ICC profile

`DecodeOptions::any_icc_profile` asks for rendering through ICC profiles that
the previous section does not admit. They include profiles outside Part 1's
restricted classes (I.5.3.3, PDF pages 171 to 173) and profiles outside the
reader's own limits. The option is off by default. A JPH file may carry any input
ICC profile with `METH` 3 (ISO/IEC 15444-15:2019 D.4, PDF pages 62 to 63), and
follows the same option. Inspection has no such option, so it reports these
files as `Unsupported` in every case.

The option's value is the ICC rendering intent, which selects the profile's
transform; the profile's own intent field is not used. The
[`emuella-j2k-icc`](../crates/emuella-j2k-icc/README.md) package reads the
profile and converts its device values to sRGB. Its README lists the profiles
that it converts and refuses. It reads major version 4 by ICC.1:2010, including
lookup-table and CMYK profiles, and matrix profiles with parametric curves of
function type 4 or negative columns. It reads major version 2 by ICC.1:2001-04,
with the [differences](../crates/emuella-j2k-icc/README.md#version-2) of that
text: a version 2 profile has no parametric curves, `lutAToBType` tables or
negative columns. Profiles of other major versions stay `Unsupported`.

- **Same results without need of the option.** The option applies to `METH` 3,
  and to a `METH` 2 profile that the previous section refuses. Every other file
  renders the same with the option as without it, whatever the intent.
  This includes newly supported non-RGB matrices. A caller that previously
  enabled the option for them now gets the widest colour channel's precision
  even below eight bits, with no intent or black-point adjustment.
- **Channel order.** Colour `n` of the file, after any palette, component
  mapping and channel definitions, is channel `n` of the profile's data colour
  space, in the order of ICC.1:2010 Table 38 (PDF page 67): C, M, Y, K for
  CMYK. A channel definition box must give a channel to every colour of the
  profile. Without the box, the file must have exactly one channel for each.
- **Device values.** An unsigned value of `B` bits is divided by `2^B - 1`. The
  same rule serves every colour space. For L\*a\*b\* data, 0 and the maximum are
  therefore the ends of each channel's range, in the encoding of ICC.1:2010
  Tables 12 and 13 (PDF page 32), and the a\* and b\* channels are unsigned with
  that encoding's offset. Part 1 describes the mapping of unsigned values only,
  and says that the ICC defines none for signed values (I.5.3.3), so a signed
  colour channel is `Unsupported` (`ColorModel`).
- **Output.** The result is always sRGB: `Rgb`, or `Rgba` with an opacity
  channel, for grey profiles too, since a lookup table can give a grey device
  value any colour. The three planes share the precision of the widest colour
  channel, but have at least 8 bits, because channels of few bits can combine to
  more colours than those bits hold. Values are clipped to 0 to 1, scaled and
  rounded as in the previous section. Opacity keeps its stored format.
- **Bounded work.** A pixel of `n` channels can read `2^n` points of a lookup
  table. An image of more than `2^(32 - n)` pixels is `Unsupported`
  (`ColorModel`) before reconstruction: 268,435,456 pixels for CMYK, and 131,072
  for 15 channels. The bound is the same for profiles without a lookup table.
  `max_output_samples` counts the profile's channels where they, with any
  opacity, outnumber the rendered ones, since each is a plane too, also when a
  palette gives them. For few channels, `max_output_samples` is reached first
  even at its default.
- **Refusals.** Premultiplied opacity, subsampled channels and a mismatch of
  channels and colours are refused as in the previous section. So are colour
  channels above 32 bits. A profile that cannot be used is `Unsupported`
  (`ColorModel`) with the package's own reason.
- **Part 2 extensions.** A JP2 or JPH file whose codestream uses an extension of
  ISO/IEC 15444-2 is `Unsupported` by the name of the extension, in rendered and
  component mode, whether or not the option is set. Only a raw codestream
  [decodes](part2-signalling.md#decoded) with them.

`apply_icc_profile` makes the same conversion of decoded components, by a
profile that the caller supplies. Its image holds the profile's device channels
only, in the profile's order, as `DecodeMode::Components` returns them. A sample
format of zero bits, or of several bytes without a byte order, is
`InvalidParameter`. The function reads no container, so palettes, channel
definitions and opacity are the caller's to resolve. The option and the function
convert the whole image on one thread, and results do not depend on the
platform.

No independent implementation or reference image has checked this rendering;
its tests compare it with values worked from the profile's own transform.

#### Black-point compensation

A profile's darkest colour is seldom the black of sRGB: ink on paper reflects
some light. By default the conversion keeps that colour, so the darkest parts of
the image are dark grey. `DecodeOptions::icc_black_point_compensation` applies
the black-point compensation of ISO 18619:2015 instead. The luminance of the
profile's darkest colour becomes 0, white does not move, and every colour between
is scaled in CIE XYZ. The option is off by default, and
`apply_icc_profile_with_black_point_compensation` does the same for decoded
components.

- **What it applies to.** The option qualifies `any_icc_profile`, and changes
  only the files that that option renders. It does nothing without that option,
  in component mode, or on a `METH` 2 profile that
  [restricted ICC](#restricted-icc) admits, since Part 1 states how such a
  profile renders. The function takes any profile, including those.
- **How the darkest colour is found.** By the profile and the intent, not by the
  image, so images with one profile are adjusted alike. The
  [package](../crates/emuella-j2k-icc/README.md#black-point-compensation) states
  the method.
- **When it is not quite black.** A darkest colour lighter than L\* 50 counts as
  one of L\* 50, so it gets darker but not black. Only luminance is matched, so a
  darkest colour with a tint can keep a trace of it.
- **Refusals.** The ICC-absolute colorimetric intent, and profiles of data other
  than grey, RGB, CMYK and L\*a\*b\*, are outside ISO 18619:2015. They are
  `Unsupported` (`ColorModel`) with the option, not rendered without
  compensation. So is a CMYK profile with transforms to CMYK of which none is a
  usable `B2A0`.

This too is implemented from the text and self-checked.

### Parts of an image

`decode_rendered_partial` renders a region or a tile, at full or reduced
resolution, from every quality layer or the first few. It serves every raw
codestream, JP2 file and JPH file whose whole image this presentation renders,
with the ICC options of `PartialDecodeOptions` where the whole image needs those
of `DecodeOptions`, and refuses every other file as `decode` does. That includes
a raw codestream that uses the [extensions of ISO/IEC
15444-2](part2-signalling.md) that `decode` serves. `decode_rendered_partial_info`
describes the output from the headers, and `decode_rendered_partial_into` writes
to the caller's storage.

- At full resolution, a part equals the same part cut from the whole rendered
  image, sample for sample. That includes the upsampling of
  [subsampled sYCC](#subsampled-sycc): a part takes the chroma samples that the
  whole image shows there, also where they lie outside the part.
- A reduction by `d` levels renders the components as they are at that
  resolution. Its image covers the reference grid divided by `2^d`, both ends
  rounded up (B.5, Equation B-15), and a part covers its own edges divided
  likewise. Component separations do not change, so subsampled components are
  held on the reduced grid as they are on the full one.
- A layer limit renders the components as those layers give them.
- For JP2, JPH and raw Part 1 presentation, each channel's `ComponentInfo`
  gives the part's origin relative to the image at the requested resolution.
  Raw codestreams decoded through the Part 2 extensions retain absolute
  coordinates on the reduced grid. For example, a region at (1, 2) in an
  image whose reference-grid origin is (4, 3) starts at absolute (5, 5).
  After one reduction its channel origins are (1, 1) relative to the
  reduced image, or (3, 3) on the absolute grid.

A part without a sample at the requested resolution is `InvalidParameter`, as is
a region or a tile outside the image. A component without a sample in the reduced
image leaves nothing to hold, and is `Unsupported` (`ComponentLayout`). So is a
selection of components, since a rendered channel is not one; the codestream
domain and a reduction beyond the decomposition levels are `Unsupported`
(`PartialDecodeMode`).

The samples of a component that goes through a palette are indices, not
intensities. A reduction or a layer limit gives indices of a lower resolution or
quality, which can name unrelated colours. An index outside the table is
`Unsupported` (`ContainerBox`) when the part shows it, and does not matter when
it does not. Decode such a file at full resolution and scale its colours to get a
smaller picture.

The limits count the rendered part, not the image, so a part of an image that is
too large to render whole is served. Damage is found where the part's decode
reads it, and a request for the whole image reads all of it.

### Signed channels

Enumerated greyscale, sRGB and sYCC carry unsigned channel values only
(I.5.3.3, Table I.10, PDF page 173), and an ICC profile's transform
takes unsigned input. The container's resulting-channel validation above
still applies, so signed colour and opacity channels in mapped or
channel-defined greyscale and sRGB files remain `InvalidInput`; a signed
component rendered directly without those boxes returns `Unsupported`
(`ColorModel`), as does any signed channel of sYCC, ICC or code point colour. Signed palette
indices and signed auxiliary channels are
admitted, and raw codestreams, which carry no colour specification, render
signed components as stored. Opacity with no colour association, colour-specific
opacity that differs between colours and out-of-table palette indices return
`Unsupported` (`ContainerBox`). Subsampled channels outside sYCC and code points with
chroma, and nonzero component registration, return `Unsupported` (`ComponentLayout`). Multiple
codestreams remain unsupported.

### JPH

JPH presentation follows JP2 presentation (15444-15 D.1), with these
differences in Annex D. A JPH file whose header flags an unknown colourspace
may omit `colr` (D.2); its colourspace is then unspecified, so rendered
requests return `Unsupported` (`ColorModel`) and component mode decodes the
file. `METH` 3 admits any input ICC profile, which is rendered only when the
caller asks for [any ICC profile](#any-icc-profile), and `METH` 5 a
parameterised colourspace (D.4), which is rendered as
[Colour code points](colour-code-points.md) describes. The box has three numbers
of two bytes and one byte more (Table D.3); any other length is `InvalidInput` for a
rendered request. Channel definitions may
give one colour to several channels and may name an application-defined colour
(D.6.2 and D.6.3); neither is rendered. At most one opacity channel, associated with the whole image, is
admitted (D.6.1), which the general presentation already renders. The native HTJ2K
routes that decoded JPH files have retired, so the general presentation serves
every JPH file it admits. A JP2 or JPH file
wrapping a codestream of the native HTJ2K component-grid profile keeps that
profile's `Unsupported` (`InputFormat`) refusal, since the profile decodes only
a raw codestream.

Classifying a JP2 or JPH file whose codestream the general path admits changes
some reported refusals. A JPH file without `colr` reports `ColorModel` rather
than a refusal of other header boxes. Component-mode partial requests for a
wrapped HTJ2K codestream that only the general path admits decode there, as
[component mode](#component-mode) describes. A JPH file whose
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

A component-mode request for a JP2 or JPH file that the domain adapter does not
admit decodes the file's codestream on the general path, with the same results
as the raw codestream: `DecodeRoute::GeneralPart1`, native components in their
own formats, subsets in requested order, and `decode_shape`,
`decode_component_info`, `decode_into` and `decode_into_with_workspace`
agreeing. This includes files whose components differ in precision or
signedness, for which inspection reports no single image description, and files
whose colour specification the presentation does not render. Inspection still
reports support for rendering, so such a file can be `Unsupported` while its
components decode. A full-image request with a quality-layer limit is served
there too. Partial requests try the established partial routes first, so a
request that they decline, for a file whose codestream the general path admits,
decodes on the general path as the codestream's request does: regions, tiles,
reductions, component and layer selections, both component domains,
caller-owned targets, `IncrementalDecoder` and partial work plans agree with
`decode_partial`. A JPH file that inspection reports as supported and that the
HTJ2K routes render as its components, with one codestream, enumerated
greyscale or sRGB colour and no palette, component mapping or channel
definition box, is admitted on the same terms. The file's presentation boxes do
not apply to these component requests.

### Files read on demand

`SourceFileDecoder` serves a JP2 or JPH file from a positioned
`CodestreamSource`. Opening walks the headers of the top-level boxes, reads the
contents of the signature, File Type and JP2 Header boxes, and scans the
codestream's headers as [`SourceDecoder`](general-part1-decode.md#open-once-source-cancellation-and-threading)
does. It never reads the contents of another box. `SourceFileLimits` bounds what
it keeps: the number of boxes, the bytes of those three, and the header bytes,
markers and tile-parts of the codestream. The number of boxes counts those at
the top level, those directly within the JP2 Header box and the compatible
brands in the File Type box, all together. Each takes up to 240 bytes of memory
besides its contents, and up to 400 while the file is being opened. The contents
that are read take up to twice their length, and four bytes more for each
component that the Image Header box states, of which there are at most 16,384. A
Bits Per Component box with any other number of entries is refused before its
entries take more. `retained_bytes` and `release_retained` are those of
`SourceDecoder`.

The boxes that were read are laid out as a small file, in which a box that was
passed over is empty, and the container parser judges that. A file is therefore
refused for the same faults as in memory, and the offset of a faulty box is given
in the real file. `decode_rendered` resolves the palette, channels and colour as
`decode` does and gives the same image. `decode_partial` gives the components
that `SourceDecoder` gives. `decode_rendered_partial` renders the same
[parts](#parts-of-an-image) as in memory and reads only the tiles that the part
needs. After opening, `rendered_shape` and `rendered_partial_info` describe the
image and [the channel queries](#discovering-rendered-channels) also report
each output format. None of these methods reads the source again.

What is not read whole cannot be judged whole, so three things differ:

- a codestream outside the general Part 1 admission is refused when the file is
  opened, and in a JPH file so is any other codestream that is outside it, where
  inspection in memory describes the file and each request is refused;
- damage in the packets of an HTJ2K tile fails the request that reads the tile,
  where inspection of a JPH file in memory finds it. Opening does check that each
  codestream is HTJ2K and ends, at EOC, with its box; and
- the offset of a fault within the codestream's headers is into those headers.

A read that the source fails is `J2kError::Source`, at its offset in the file. A
codestream whose headers ask for bytes beyond its box is
`J2kError::TruncatedInput`.

### Annex G qualification

The rendered-pixel Layer 2 journey ([testing](testing.md#rendered-annex-g-comparison))
compares rendered output with the locked ISO/IEC 15444-4:2024 Annex G
references at the Table G.1 limits. The claims are:

- JP2 files 1, 2, 3, 4, 6 and 9 render within their limits, all on
  the general Part 1 path (`general-part1`).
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
- JP2 files 5, 7 and 8 render through restricted ICC presentation with peak
  error 1. So do the matching JPH files at every `B_MAGB` variant the
  catalogue lists above 11, and JPH file 8 at its only variant, `B_MAGB` 11.
- The `B_MAGB` 11 variants of JPH files 5 and 7 do not meet their limit:
  file 5 renders with peak error 22 and file 7 with peak error 6, so the
  codec makes no claim for JPH file 7 at `M_MAGB` 12 or 11, nor for JPH file 5
  at `M_MAGB` 11. Both are lossy transcodes. Their decoded components differ
  from the JP2 file's: file 5 in 0.4% of samples by at most 2, and file 7 by
  at most 653 of 65535, against 28 for the `B_MAGB` 15 variant. The
  conversion amplifies these
  differences where a colour lies near the black end of an sRGB channel. The
  catalogue records the lower variants' limits as provisional, and revising
  them is a contract matter for `emuella-testdata`, as for files 9 and 10.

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
reordering channel definitions and opacity, signed sYCC, restricted ICC
matrix profiles with identity, gamma, table and parametric (types 0 to 3)
curves over channels of 5, 8, 12 and 16 bits in JP2 and JPH files, non-RGB
matrices with reordered 5-, 6- and 7-bit channels through whole, partial
and positioned reads, input and
display monochrome profiles with and without opacity, each refused profile
class, version, PCS and colour space, LUT-based, type 4 parametric,
malformed and truncated profiles, signed, premultiplied and out-of-profile
ICC channels, more channels than an ICC profile's colours with and without
channel definitions, unknown colourspaces, component mode for JP2 files with uniform and differing
component formats, mixed direct and palette mappings reordered by channel
definitions, straight, premultiplied, shared and differing opacity, grey with
opacity, auxiliary channels, raw greyscale and RGB at 16, 17 and 32 bits, other
raw component counts, subsampling, output limits, out-of-table indices and
truncated input, with shape, both layouts and caller-owned output for each
rendered case. For any ICC profile it covers a CMYK lookup-table profile with
and without the option, with reordering channel definitions and opacity, and in
JP2 and JPH files; the other profile classes, colour spaces and intents;
restricted profiles, which render alike with either setting; each refusal and
the work bound; `apply_icc_profile` on decoded components; and black-point
compensation in a file and on components, with its refusals. It works the
expected values from the profile's own tables. The `restricted_icc` module's
unit tests check the profile reader's refusals, each curve form, the power
function and the sRGB encoding. The bounded profile's vectors in
`crates/emuella-j2k-test-support/tests/jp2_presentation.rs` check the
general presentation on that profile and on its neighbours.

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
