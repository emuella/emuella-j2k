# Supported profiles

Emuella inspects JPEG 2000 and HTJ2K structures and implements selected encode
and decode requests. Choose the operation and output you need before treating an
input as supported. [Inspection](decoding-profiles.md#htj2k-decoding-and-support-admission),
packet validity, decode admission and reconstructed pixels are distinct results.
The Rust facade reports unsupported features rather than claiming general
JPEG 2000, HTJ2K or JP2 conformance.

## I want to inspect an input

`inspect` accepts raw J2K/HTJ2K codestreams and JP2/JPH containers within its
parser bounds. It returns metadata and a support classification without
allocating image samples. A structurally accepted input may still be outside
decode admission. In particular, JPH colour interpretation and
mixed classic/HT code-blocks have narrower bounds than structural
inspection; see [JPH inspection](decoding-profiles.md#jph-inspection) and the
[HTMIX decoding decision](htmix-decoding.md).

Inspection also reads the headers of raw codestreams that use ISO/IEC 15444-2
extensions and names each one ([Part 2 signalling](part2-signalling.md)). Only
the multiple component transforms, the non-linear point transforms, variable DC
offsets, variable scalar quantisation, trellis coded quantisation, arbitrary
decomposition styles, whole-sample symmetric kernels, precinct-dependent
quantisation, the block coder extensions, visual masking and precinct lengths
are decoded, from raw codestreams; see
[Part 2 component transforms](part2-component-transforms.md),
[Part 2 point transforms](part2-point-transforms.md),
[Part 2 offsets and deadzones](part2-offsets-and-deadzones.md),
[Part 2 trellis coded quantisation](part2-trellis-quantisation.md),
[Part 2 arbitrary decomposition](part2-arbitrary-decomposition.md),
[Part 2 symmetric kernels](part2-symmetric-kernels.md),
[Part 2 precinct-dependent quantisation](part2-precinct-quantisation.md),
[Part 2 bypass start](part2-block-coder.md) and
[Part 2 visual masking](part2-visual-masking.md).

`read_jpx` describes the structure of a [JPX file](jpx.md), and
`read_jpx_codestream` gives any one of its codestreams, which decodes as a raw
one does. `decode_jpx_layer` renders any one of its [compositing
layers](jpx.md#rendering-a-compositing-layer), and `compose_jpx` the pictures and
times that a file's [composition](jpx.md#composing-the-layers) makes of them.
`compose_jpx_thread` adds those of its [layer
extensions](jpx.md#presentation-threads), and `write_jpx` [writes](jpx.md#writing-a-file)
files with any of this. `inspect` and `decode` refuse a file
that is JPX only.

## I want to decode pixels

| Input and request | Supported output to start with | Exact contract |
|---|---|---|
| Classic Part 1 raw J2K or JP2, selected full-image requests | Rendered greyscale/RGB or native components, according to format and admission; component zero of the Profile-0 P0.10 and P0.13 shapes before the inverse component transformation, through the general Part 1 path's domain adapter | [Native planes](native-planes.md), [precision](part1-precision.md), [decoder profiles](decoding-profiles.md) |
| Other raw classic Part 1 J2K inside the general envelope (any tile grid, tile-parts, origin and sampling, 1- to 32-bit precision, reversible 5/3 or irreversible 9/7 with RCT or ICT, main- and tile-header COD/COC/QCD/QCC/POC, PPM/PPT, any progression, precincts, layers, SOP/EPH, code-block style) | Full-image native components, and native components of the whole image, a region or a tile at full or reduced resolution, with an optional quality-layer limit, through `decode_partial`, in the image or codestream component domain; reduced component zero of the Profile-0 P0.04 and P0.14 shapes before the inverse component transformation, through the domain adapter | [General Part 1 component decode](decoding-profiles.md#general-part-1-component-decode), [design](general-part1-decode.md) |
| JP2 with selected palette, mapping, channel order or straight alpha | Full rendered U8 greyscale, RGB or RGBA in either layout, through the general presentation | [JP2 presentation](jp2-presentation.md) |
| JP2 or JPH whose codestream is inside the general envelope, with enumerated greyscale, sRGB or sYCC colour or a restricted ICC (`METH` 2) Monochrome or Three-Component Matrix-Based input or display profile, or a JPH file with colour code points (`METH` 5) | Full-image rendered greyscale, RGB or RGBA through `decode`, each channel at its own precision; sYCC, restricted ICC and [code point](colour-code-points.md) colour converted to sRGB at the widest colour channel's precision; other ICC profiles stay `Unsupported` unless the caller sets `DecodeOptions::any_icc_profile`, which renders those of versions 2 and 4 that `emuella-j2k-icc` converts, such as CMYK and lookup-table profiles, as sRGB, optionally with black-point compensation | [General presentation](jp2-presentation.md#general-presentation), [restricted ICC](jp2-presentation.md#restricted-icc), [any ICC profile](jp2-presentation.md#any-icc-profile) |
| Any input that `decode` renders whole through the general presentation, a rendered part | `decode_rendered_partial` of a region or a tile, at full or reduced resolution, with an optional quality-layer limit and the ICC options of the whole image; raw codestreams that need ISO/IEC 15444-2 are excepted | [Parts of an image](jp2-presentation.md#parts-of-an-image) |
| Classic Part 1 positioned source with selected regions | Requested native components with their source geometry, on the general Part 1 path; rendered output of a raw codestream needs the input in memory, and `SourceFileDecoder` renders a JP2 or JPH file, whole or in part | [Decoder profiles](decoding-profiles.md#classic-part-1-regional-output-with-reversible-mct), [source index](part1-source-index.md), [files read on demand](jp2-presentation.md#files-read-on-demand) |
| Raw HTJ2K and JPH from the lossy encoder's two-level irreversible profile | The same requests as for other HTJ2K inside the general envelope, on the general Part 1 path | [Decoder profiles](decoding-profiles.md#htj2k-decoding-and-support-admission), [irreversible foundation](ht-lossy-foundations.md) |
| Raw HTJ2K component-zero requests of the admitted HTONLY shapes | Planar codestream component zero before the inverse component transformation, through the general Part 1 path's domain adapter; every other request through the general path | [Decoder profiles](decoding-profiles.md#native-reduced-and-regional-requests), [testing matrix](testing.md#bounded-ds0-result) |
| Other raw HTJ2K, HTONLY or HTMIX, inside the general envelope (the classic Part 1 constructs above, with HT or mixed code-blocks) | The same native component requests as for classic Part 1 inside the general envelope | [General Part 1 component decode](decoding-profiles.md#general-part-1-component-decode), [design](general-part1-decode.md) |
| JP2 or JPH wrapping a J2K or HTJ2K codestream inside the general envelope, including components of mixed precision or signedness | In `DecodeMode::Components`: full-image native components with an optional quality-layer limit, and the whole image, a region or a tile at full or reduced resolution, with component and quality-layer selection, through `decode_partial`, decoded as the codestream is without its presentation boxes | [JP2 component mode](jp2-presentation.md#component-mode), [General Part 1 component decode](decoding-profiles.md#general-part-1-component-decode) |
| A frame of a Motion JPEG 2000 file, or one of its two fields | What a JP2 file of the same codestream and JP2 Header box supports, whole, in part or as a rendered region | [Motion JPEG 2000](motion-jpeg-2000.md#pictures) |

Native components are codestream samples, not necessarily display channels.
`ImageInfo` describes the reference image; component descriptors carry native
sampling and origin where they differ. `DecodeMode::Rendered` may apply a
JP2 presentation, while `DecodeMode::Components` preserves native
component meaning. A successful selected component request does not imply
all-component, full-image, rendered, interleaved, JPH or another reduction
request. [Exact decoder profiles](decoding-profiles.md) state those neighbours.

Some selected regional paths reconstruct only the required component or
spatial window; their request and resource limits differ. Use the
[decoder profiles](decoding-profiles.md) and
[lossy HT public contract](ht-lossy-public-api.md#native-decoding) before
relying on region, caller-buffer or workspace behaviour.

## I want to encode an image

| Input and output | Significant boundary | Exact contract |
|---|---|---|
| Unsigned U8/U16_LE greyscale or RGB to lossless Part 1 raw J2K | Selected single-tile D2 route, with checked resource limits for explicit-limit APIs | [Scalable lossless](scalable-lossless.md) |
| Eight positional U16_LE components to lossless raw J2K | Native components, no inferred colour roles or MCT | [Eight-component coding](native-eight-components.md) |
| Intermediate 9–15-bit unsigned greyscale to lossless Part 1 | Two-byte storage and bounded levels/tiling; not RGB or target-rate at these precisions | [Part 1 precision](part1-precision.md) |
| Greyscale/RGB to target-rate Part 1 J2K or JP2 | Bounded irreversible profile; rate and distortion evidence are scoped | [Rate control](encoder-rate-control-calibration.md) |
| U8/U16_LE greyscale or RGB to lossless HTJ2K raw or JPH | Zero or one reversible decomposition in the selected profile | [Architecture contract](architecture.md#bounded-reversible-htj2k-encode-and-jph-output) |
| U8/U16_LE greyscale or RGB to lossy HTJ2K raw or JPH | Exactly two irreversible levels, checked rate and resource envelope; unattainable rates fail | [Lossy HT public API](ht-lossy-public-api.md) |
| Any image to a raw Part 1 or HTJ2K codestream described by its parameters | Quality layers of classic and HT code-blocks by coding passes, bytes, bits a sample or PSNR, and precision to 27 bits; point transforms, irreversible component stages, DC offsets, deadzones, trellis coded quantisation, arbitrary decomposition and symmetric kernels of [Part 2](part2-encoding.md), self-checked; maximum shift regions of interest, in any lossless image to 12 bits, or to 11 under the component transform; several HT sets in a code-block, which more than one layer of a target gives HT ones, and regions in HT code-blocks are self-checked and unread by the other decoders tried; the 2K and 4K digital cinema profiles of Part 1, and none of SMPTE or DCI | [General encoding](general-encode.md) |
| The same, or an existing complete Part 1 or HTJ2K codestream, to JP2 or JPH | Unsigned greyscale, sRGB or sYCC, an ICC profile that the format admits, or in JPH colour code points, with palettes, opacity and other channel definitions, resolution, and XML, UUID, UUID Info and Intellectual Property boxes | [Writing JP2 and JPH files](file-writing.md) |
| The same, as the frames of a Motion JPEG 2000 file | One size and one set of components for a track, whole frames or two fields, colour as in a JP2 file, with uncompressed audio and edit lists | [Writing Motion JPEG 2000](motion-jpeg-2000.md#writing) |

These rows are independent profiles. Container availability for one encoder
does not make it available for another. Input layout, precision, dimensions,
rate and output-capacity restrictions belong to the linked contracts.

The last three rows are the [general encoder](general-encode.md), called as
`encode_general`, `encode_general_file` or `Mj2Writer::encode_frame` and
described by codestream parameters rather than by profile, and the file writers
that it shares with `wrap_codestream` and `Mj2Writer::write_frame`. The encoder takes any tile grid, component count and
sampling, writes classic or HT code-blocks, lossless or quantised with step
sizes that the caller sets, and offers progression order changes and the
optional marker segments. The other encoders keep their own routes and output.

## Where is the evidence?

[Testing](testing.md) records self-contained verification, opt-in corpus
qualification, selected HTONLY points and the conformance-worker procedure.
Focused contracts retain their own resource bounds and qualification links.
Those observations are scoped to their named revisions and inputs; they do
not widen the supported operation table above. Decoded-pixel conformance
is claimed for the Part 4 (ISO/IEC 15444-4:2024) J2K records of Class 0
Profile 0 (16 records), Class 0 Profile 1 (7 records), Class 1 Profile 0
(35 records), Class 1 Profile 1 (17 records) and the three J2K records of
Class 1HF Profile 1, on suite revision 25 at the codec and catalogue
revisions the [Part 1 J2K class results](testing.md#part-1-j2k-class-results)
name. The P1.04 choice group passes through its three-level reduced
alternative at the P4 increment 1 revisions, and the P0.03, P0.15 and P1.04
choice groups pass through their full-resolution windowed alternatives on the
general Part 1 path at the P4 increment 2 revisions. The HTJ2K claim is the
DS0 (Profile 0) and DS1 (Profile 1) derived sets at Classes 0 and 1, in both
the HTONLY and HTMIX coding modes, at `M_MAGB` 27 for reversible codestreams
and 26 for HTIRV ones, on suite revision 25
([derived-set results](testing.md#revision-25-derived-set-results)). Suite
revision 25 has no Profile 1 HTMIX codestream, so the DS1 HTMIX claim rests on
DS0 being a subset of DS1 (ISO/IEC 15444-4 6.1). The
HTIRV claim holds for irreversible HT tile-components with up to five
decomposition levels; deeper ones are tracked by
[emuella-j2k#171](https://github.com/emuella/emuella-j2k/issues/171). No revision-25 derived-set codestream
has a `B_MAGB` above 18, so decoding above 18 rests on project-authored tests.
The three HTJ2K Class 1HF `hifi_ht1_02` records also pass within their
limits. This is the derived-set claim, not general Part 15 or JPEG 2000
conformance. Rendered output is compared with the Annex G references of
ISO/IEC 15444-4:2024, including JP2 and JPH files 5, 7 and 8 through their
restricted ICC profiles; [JP2 presentation](jp2-presentation.md#annex-g-qualification)
states those claims.
