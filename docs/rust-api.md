# Rust application API

Start applications with the `emuella-j2k` package and `emuella_j2k` imports.
The [getting-started example](getting-started.md) creates, inspects and decodes
an image entirely in memory. The API is preparing its first release and may
change. Choose a supported input **and request** from the
[profile guide](supported-profiles.md); inspection success alone does not
establish pixel decode support or general JPEG 2000/HTJ2K conformance.

## Choose an operation

| Consumer task | Public entry points and principal types | Contract and example |
|---|---|---|
| Examine bytes without reconstructing samples | `inspect`, `InspectOptions`, `Metadata`, `InputFormat`, `SupportStatus` | [Inspection and failure distinctions](error-handling.md), [profiles](supported-profiles.md#i-want-to-inspect-an-input) |
| Learn the layers, progression, decomposition levels and code-blocks of a codestream, and the colour specification of a file | `inspect_coding`, `CodingInfo`, `ComponentCodingInfo`, `inspect_file_color`, `FileColorInfo`, `inspect_color_code_points`, `ColorCodePoints` | Header reading only: a tile's own overrides are not followed, and a codestream with ISO/IEC 15444-2 extensions has no `CodingInfo` |
| Obtain owned full-image output | `decode`, `DecodeOptions`, `DecodeMode`, `Image`, `ImageData`, `ComponentInfo` | [In-memory round trip](getting-started.md), [native planes](native-planes.md), [JP2 presentation](jp2-presentation.md) |
| Discover shape and provide output storage | `decode_shape`, `DecodeShape`, `decode_component_info`, `decode_into`, `ImageInfo`, `ImageViewMut`, `PlaneMut` | [Sizing and padded caller output](caller-owned-output.md) |
| Select native components, a region, tile or reduction | `decode_partial`, `decode_partial_info`, `decode_partial_component_info`, `decode_partial_into`, `PartialDecodeOptions` | [Exact decoder request profiles](decoding-profiles.md); discovery must use the same request as execution |
| Decode many requests from one positioned source, with cancellation and work counts | `SourceDecoder`, `CodestreamSource`, `Part1SourceIndexLimits`, `Part1DecodeWork`, `J2kError::Cancelled` | [Open-once source](general-part1-decode.md#open-once-source-cancellation-and-threading); raw codestreams the general Part 1 path admits |
| Render a region, tile, reduction or the first quality layers | `decode_rendered_partial`, `decode_rendered_partial_info`, `decode_rendered_partial_into` | [Parts of an image](jp2-presentation.md#parts-of-an-image); this is separate from native partial output |
| Decode a JP2 or JPH file from one positioned source, without reading it whole | `SourceFileDecoder`, `SourceFileLimits`, `CodestreamSource` | [Files read on demand](jp2-presentation.md#files-read-on-demand); rendered images, and components as `SourceDecoder` gives them |
| Find the JPIP data-bins of a raw, JP2 or JPH codestream, and those that a view window needs | `DataBinIndex`, `DataBinTiles`, `TileBins`, `DataBinWindow`, `WindowPlan`, `DataBinBoxes` | [The data-bins](jpip.md#the-data-bins); it finds and reads coded bytes and decodes no samples |
| Stop a decode that is running | `decode_with_stop`, `decode_partial_with_stop`, `decode_rendered_partial_with_stop`, the `_with_stop` methods of `SourceDecoder` and `SourceFileDecoder`, `J2kError::Cancelled` | [Cancellation](general-part1-decode.md#open-once-source-cancellation-and-threading) |
| Convert decoded components to sRGB with an ICC profile | `apply_icc_profile`, `apply_icc_profile_with_black_point_compensation`, `IccRenderingIntent` | [Any ICC profile](jp2-presentation.md#any-icc-profile) |
| Encode lossless or target-rate Part 1 | `encode`, `encode_into`, `ImageView`, `Plane`, `EncodeOptions`, `EncodeQuality`, `OutputFormat` | [Getting started](getting-started.md), [precision](part1-precision.md), [rate control](encoder-rate-control-calibration.md) |
| Budget the selected raw D2 lossless encoder | `lossless_encode_requirements`, `encode_with_limits`, `LosslessEncodeLimits`, `LosslessEncodeRequirements` | [Scalable lossless resource contract](scalable-lossless.md), [eight positional bands](native-eight-components.md) |
| Encode lossless HTJ2K raw or JPH | `encode_htj2k`, `encode_htj2k_jph`, `Htj2kEncodeOptions` | [Zero/one-level reversible HT profile](architecture.md#bounded-reversible-htj2k-encode-and-jph-output) |
| Encode target-rate HTJ2K raw or JPH | `encode_htj2k_lossy`, `encode_htj2k_lossy_jph`, `Htj2kLossyEncodeOptions` | [Two-level irreversible HT profile](ht-lossy-public-api.md); invalid and unattainable rates fail |
| Encode by codestream structure: any tile grid, sampling, component count, precision to 27 bits, quantiser steps, progression, markers and classic or HT code-blocks, to a raw codestream | `encode_general`, `encode_general_with`, `encode_general_into`, `general_encode_requirements`, `general_encode_components`, `GeneralEncodeImage`, `GeneralEncodeComponent`, `GeneralEncodeOptions`, `GeneralEncodeMarkers`, `GeneralEncodeControl`, `GeneralEncodePart2` | [General encoding](general-encode.md), [choices below](#general-encoding) |
| Write a JP2 or JPH file with its colour, channels, palette, resolution and metadata, round a codestream or an image | `wrap_codestream`, `wrap_codestream_into`, `encode_general_file`, `encode_general_file_into`, `FileWriteOptions`, `FileFormat`, `FileColor`, `FilePalette`, `FileChannelSource`, `FileChannelDefinition`, `FileChannelKind`, `FileChannelAssociation`, `ResolutionInfo`, `GridResolution`, `FileMetadata`, `FileImageHeader` | [Writing JP2 and JPH files](file-writing.md) |
| Read the XML, UUID, UUID Info and Intellectual Property boxes of a JP2 or JPH file, in memory or from a positioned source | `read_file_metadata`, `read_source_file_metadata`, `SourceFileMetadata`, `FileMetadataBox`, `FileMetadata`, `FileMetadataPlace`, `FileMetadataLimits` | [Reading metadata](file-writing.md#reading-metadata); payloads are borrowed and not parsed |
| Take the ICC profiles of a JP2 or JPH file as it has them, in memory or from a positioned source | `read_file_icc_profiles`, `read_source_file_icc_profiles`, `SourceFileIccProfiles`, `FileIccProfile`, `FileMetadataLimits` | [Reading ICC profiles](file-writing.md#reading-icc-profiles); the bytes are borrowed and not parsed |
| Describe a JPX file, and take any one of its codestreams to decode as a raw one | `read_jpx`, `read_jpx_codestream`, `JpxFile`, `JpxLimits`, `JpxRule`, `JpxDeparture` | [JPX files](jpx.md). `JpxFile::departures` lists [the rules that a file breaks](jpx.md#departures) |
| Render one compositing layer of a JPX file | `decode_jpx_layer` | [Rendering a compositing layer](jpx.md#rendering-a-compositing-layer) |
| Compose and animate the layers of a JPX file, one picture at a time | `compose_jpx`, `JpxFrames`, `JpxPausedFrames`, `JpxFrame`, `JpxFrameLimits`, `JpxComposition`, `JpxInstructionSet`, `JpxInstruction`, `JpxCrop`, `JpxRotation` | [Composing the layers](jpx.md#composing-the-layers) |
| Play a presentation thread that layer extensions add to a JPX file | `compose_jpx_thread`, `JpxLayerExtension`, `JpxCompositingGroup` | [Presentation threads](jpx.md#presentation-threads) |
| Write a JPX file | `write_jpx`, `write_jpx_into`, `JpxContents`, `JpxCodestreamSource`, `JpxCodestreamGroup`, `JpxCodestreamItem`, `JpxVendorFeature` | [Writing a file](jpx.md#writing-a-file) |
| Read a Motion JPEG 2000 file: decode its frames and fields, find the one shown at a time, and take its audio samples | `Mj2Movie::read`, `Mj2Track::sample_at`, `Mj2Track::frame`, `Mj2Track::samples_from`, `Mj2Frame::decode`, `Mj2Frame::decode_partial`, `Mj2Frame::decode_rendered_partial`, `Mj2Picture` | [Motion JPEG 2000](motion-jpeg-2000.md); audio is not decoded, and nothing that composes tracks is applied |
| Write a Motion JPEG 2000 file a frame at a time, of codestreams or images, with uncompressed audio and edit lists | `Mj2Writer::new`, `Mj2Writer::add_video_track`, `Mj2Writer::add_video_track_owned`, `Mj2Writer::add_audio_track`, `Mj2Writer::write_frame`, `Mj2Writer::encode_frame`, `Mj2Writer::write_audio`, `Mj2Writer::set_edits`, `Mj2Writer::finish`, `Mj2WriteOptions`, `Mj2VideoOptions`, `Mj2AudioOptions`, `Mj2AudioEncoding`, `Mj2TrackOptions` | [Writing Motion JPEG 2000](motion-jpeg-2000.md#writing) |

Native `DecodeMode::Components` preserves codestream component meaning.
Rendered mode applies only admitted colour/palette/channel/alpha projections.
A component may have a different grid, precision or signedness from the
reference image; use `Image::component_info` and partial component discovery
for those routes. Rendered channel descriptors have no source component index.
See [native component grids](decoding-profiles.md#full-native-component-grids).

## Full decode and inspection options

`DecodeOptions::default()` requests rendered output, all components, all
quality layers, planar layout, no best-effort attempt and the built-in decode
limits. Each field in the
tables below has a chainable `with_<field>` setter on its options type; see
[compatibility](#compatibility-and-specialised-api).

| Field | Meaning and combinations |
|---|---|
| `mode` | `Rendered` requests presentation; `Components` requests native samples. Supported profiles differ. |
| `requested_components` | `All`, or `Indices(Vec<u16>)` of source component indices. Explicit selection requires component mode; indices must be non-empty, unique and in range. Output follows the requested order. A selected component is the reconstructed image component after any inverse component transform; some named profile routes instead return the transformed codestream component zero for an explicit selection of component zero, as the [decoder profile contracts](decoding-profiles.md#general-part-1-component-decode) list. |
| `max_quality_layers` | `None` reconstructs all layers. `Some(0)` is invalid. Positive limits require component mode and the admitted profile. A full-image limit on a raw J2K or HTJ2K codestream, or a JP2 or JPH file, whose codestream the general Part 1 path admits, is served by that path, which returns reconstructed image components even where the domain adapter returns the transformed component zero without a limit; other full-image genuine truncation is bounded to the raw single-component two-layer LRCP profile with full planar output, which the general Part 1 path decodes. |
| `target_layout` | `Planar` returns one byte vector per component; `Interleaved` returns one pixel-interleaved byte vector. Native grids that differ cannot be assumed interleavable. Caller-output execution derives this choice from its target variant. |
| `allow_best_effort_backend_decode` | Default `false`. Legacy compatibility attempt for selected native Part 1 inputs classified unsupported; it may still fail. It enables no external codec and does not admit JPH, raw HTJ2K or unknown formats. |
| `limits` | `DecodeLimits` budgets; see [caller decode limits](#caller-decode-limits). `decode_shape` and caller-output execution apply them too. |
| `any_icc_profile` | Default `None`. `Some(IccRenderingIntent)` also renders JP2 and JPH files whose ICC profile Part 1 does not admit, as sRGB, under that rendering intent. No effect in component mode; see [any ICC profile](jp2-presentation.md#any-icc-profile). |
| `icc_black_point_compensation` | Default `false`. `true` also maps the luminance of the darkest colour of a profile that `any_icc_profile` renders to 0, or part of the way when that colour is lighter than L\* 50. No effect without that option, in component mode or on a profile that Part 1 admits; see [black-point compensation](jp2-presentation.md#black-point-compensation). |

`InspectOptions` has two independent booleans, both defaulting to `true`, and
a `limits` pre-flight budget described under
[caller decode limits](#caller-decode-limits).
`preserve_raw_metadata` retains selected raw metadata records; turning it off
does not skip structural parsing. `classify_support` requests the implemented
decode-support classification; disabling it yields `SupportStatus::Unknown`.
`Supported`, `Unsupported { feature, detail }` and `Unknown { detail }` describe
inspection's classification, not a promise for every later option combination.
`permits_decode()` is true only for `Supported`.

`Metadata` reports detected `format`, optional image/codestream/container
descriptions, `support` and preserved `records`. `InputFormat` distinguishes
`Jp2`, `J2kCodestream`, `Jph`, `Htj2kCodestream` and `Unknown`. Optional fields
must be handled as optional rather than invented when absent. Image metadata
is distinct from the resolved output of `decode_shape`.

## Partial requests

`PartialDecodeOptions::default()` selects no region or tile, full resolution,
all components and layers, and planar output. It describes native component
output; rendered partial output uses its explicitly named functions above.

| Field or type | Meaning |
|---|---|
| `region: Option<Region>` | Image-relative, full-resolution reference-grid origin `x`, `y` plus positive `width`, `height`; a contained half-open rectangle. Mutually exclusive with `tile`. |
| `tile: Option<TileSelection>` | Zero-based SIZ grid `tile_x`, `tile_y`, resolved to a clipped image-relative tile rectangle. Mutually exclusive with `region`. |
| `resolution` | `Full`, or `Reduced { discard_levels }`; permitted levels and endpoint projection depend on the route. |
| `components` | `ComponentSelection::All` or explicit source indices; profile-specific selections remain enforced. |
| `max_quality_layers` | `None` or a positive leading-layer limit in admitted profiles. Region/reduction requests do not inherit the profile routes' genuine two-layer truncation profile; the general Part 1 path truncates the raw codestreams, and JP2 and JPH files, whose codestream it admits with any region, tile or reduction. |
| `target_layout` | `Planar` by default; interleaved admission depends on the profile. |
| `component_domain` | `ComponentDomain::Image` by default: reconstructed image components after any inverse RCT or ICT; several named profile routes keep returning the transformed component zero for an explicit selection of component zero alone, and the general path serves other selections and reductions in this domain. `ComponentDomain::Codestream` returns codestream components before that transformation, as Part 4 Class 0 compares; it is refused where a selected transformed component could need more than its signalled precision. |
| `any_icc_profile`, `icc_black_point_compensation` | For rendered partial output, what the same fields of `DecodeOptions` do for the whole image; no effect on native component output. |
| `limits` | `DecodeLimits` budgets for the requested window, applied by every partial, rendered-partial, discovery and prepared entry point. |

Use [decoder profiles](decoding-profiles.md#native-reduced-and-regional-requests)
for coordinate projection and supported neighbours, and
[positioned-source decoding](part1-source-index.md) for preparation, reuse,
source lifetime, execution limits and workspace contracts. A full-image shape
does not size a partial request, and `ImageInfo` alone does not size unequal
native planes. These advanced paths require their own discovery APIs.

## Caller decode limits

Decoding untrusted input allocates output and working storage from declared
header geometry. `DecodeLimits` lets a caller lower that bound below the
built-in caps. `max_output_samples` is the total number of output samples a
request produces: each selected native component's width × height after
region, tile and resolution reduction, summed. Rendered requests count each
rendered channel on the reference grid, and never fewer channels than the
codestream has components. The default,
`DecodeLimits::BUILT_IN_MAX_OUTPUT_SAMPLES` (256 Mi samples), keeps the
built-in behaviour. A larger value is accepted, but the built-in caps,
including narrower per-component caps on some routes, still apply. Zero is
`InvalidParameter`. Build a budget with
`DecodeLimits::default().with_max_output_samples(n)` and pass it with
`DecodeOptions::with_limits` or `PartialDecodeOptions::with_limits`.

The count comes from inspected headers and the request before any packet
preparation, decode work or output allocation, on every entry point that takes
`DecodeOptions` or `PartialDecodeOptions`, including discovery and the `*_into`
variants. A request over budget fails with `J2kError::LimitExceeded { limit,
requested, maximum }`; caller-owned output is untouched. No partial route
reconstructs the full image to crop it, so a partial request's budget covers
its own output. `InspectOptions::limits`
(set with `InspectOptions::with_limits`) is a pre-flight check: a lowered
budget makes `inspect` fail with the same error when the full-resolution,
all-component native decode would exceed it. Rendered output can need more,
and decode checks that itself. Positioned-source preparation
takes a `Part1ComponentDecodeRequest` rather than these options and keeps its
existing `Part1SourceIndexLimits` and built-in bounds.

`max_threads` is the one budget honoured exactly, in either direction.
`DecodeLimits::default().with_max_threads(n)` lets a decode on the general
Part 1 path use up to `n` threads, counting the calling thread, at most
`DecodeLimits::BUILT_IN_MAX_THREADS`, and `with_max_threads(1)` decodes on the
calling thread alone. Left at its default, which reads as one, the budget is
the parallelism of rayon's current pool: in a build with the
`parallel` feature, as many threads as rayon's current pool has, and one
otherwise. Writing a value other than one to the field also sets the budget
exactly, while writing one keeps the default. `DecodeLimits::decode_threads`
reports the budget a decode would use. The general path runs its tile workers
on scoped threads of its own. Threads sharing the work of a tile that the
calling thread decodes run on rayon's current pool when it has room for them,
and the calling thread waits for them; other threads sharing work are scoped
threads too. Set a budget when running several decodes at once, such as from
a rayon parallel iterator. Threads take needed tiles first, one per tile, and
threads left spare share a tile's code-blocks and synthesis. Output is
identical to a serial decode. A thread the operating system refuses lowers the
parallelism instead of failing the decode. More threads decode more tiles at
once and so hold more memory, but only as many as keep their coefficient
planes and packet state within
[bounds that no number of threads raises](general-part1-decode.md). Zero is
`InvalidParameter`. Builds without the `std` feature ignore it.
`SourceDecoder` checks `max_output_samples` against every request, as a
lowered budget is checked elsewhere, before any payload read.
`SourceFileDecoder` does so for component requests, and for rendered ones checks
it as `decode` does.

## Encoding choices

`EncodeOptions::default()` chooses JP2, LRCP, reversible 5/3, lossless coding,
zero decomposition levels, one untiled image (`tile_size: None`) and no added
metadata. `format` is `OutputFormat::Jp2` or `J2kCodestream`.
`progression_order` names `Lrcp`, `Rlcp`, `Rpcl`, `Pcrl` or `Cprl`; exposed
values do not imply every encoder accepts them. `transform` names
`Reversible53`, `Irreversible97` or `Unknown`. `quality` is `Lossless` or
`TargetRate { bits_per_pixel }`. Rate measures complete raw-codestream bits per
reference-grid pixel, excluding container overhead. The Part 1 target-rate
profile requires LRCP, irreversible 9/7 and two levels; invalid, unsupported
or unattainable combinations return errors.

`decomposition_levels` and optional `TileSize { width, height }` are bounded by
the selected encoder. `metadata` contains `MetadataRecord { kind, label,
bytes }`; `MetadataKind` includes XML, UUID, unknown boxes and unknown markers,
but baseline encoding does not admit arbitrary supplied records. Consult the
[profile guide](supported-profiles.md#i-want-to-encode-an-image) and linked
contracts before changing these fields. `encode_into` appends to a caller-owned
`Vec<u8>`; it is separate from pixel `decode_into` and is not a fixed-capacity
output-slice API.

The separate HT functions choose raw/JPH output by function name.
`Htj2kEncodeOptions::default()` selects zero reversible levels; only zero or one
is admitted. `Htj2kLossyEncodeOptions::new(bits_per_pixel)` selects the separate
two-level, no-MCT irreversible profile. Its checked budget and finite search
can return an unattainable-rate result. Neither HT type is a way to request
arbitrary Part 1 `EncodeOptions` combinations.

## General encoding

`encode_general` takes a `GeneralEncodeImage`, which is an area of the
reference grid and a slice of `GeneralEncodeComponent`, and
`GeneralEncodeOptions`. `GeneralEncodeOptions::default()` chooses one tile,
LRCP, no component transform and classic code-blocks, and
`GeneralEncodeComponent::new` the reversible 5/3 transform, so the image decodes
to the samples given. `general_encode_components` describes an `ImageView`.
`GeneralEncodeQuantization` chooses the 9/7 transform with quantiser steps, of
which `GeneralEncodeStep::derived_for_size` gives the one [for a
size](general-encode.md#parameter-model),
`GeneralEncodeBlockCoder` classic or HT code-blocks or the shorter of the two,
and `GeneralEncodeCoding` how one component differs from the rest.
`GeneralEncodeComponent::with_region` marks samples, as a `GeneralEncodeRegion`,
that are to be coded [before all others](general-encode.md#region-of-interest).

`GeneralEncodeOptions::with_profile` declares a digital cinema profile,
`GeneralEncodeProfile::Cinema2k` or `Cinema4k`, at a frame rate. It changes no
other parameter. One that breaks a constraint of the profile is
`J2kError::InvalidParameter` with its name, and a codestream over the profile's
size is `J2kError::LimitExceeded`. The
[guide](general-encode.md#digital-cinema-profiles) lists what each profile
takes.

`encode_general_with` adds `GeneralEncodeMarkers`, which holds progression order
changes, quality layers and the optional marker segments, and
`GeneralEncodeControl`:

| Field | Meaning |
|---|---|
| `max_threads` | The most threads, counting the calling one, at most `GeneralEncodeControl::MAX_THREADS`. Unset, it is the size of rayon's current pool with the `parallel` feature and one without. Their number never changes the codestream. |
| `max_working_bytes` | The most working storage at once. `general_encode_requirements` tells the least of it before the samples exist; coded data adds to that, and so do the [tables and arrays of Part 2](part2-encoding.md#bounds) in the main header. |
| `max_output_bytes` | The longest codestream to return. Comments that alone take more are refused before any is copied. |
| `stop` | An `AtomicBool` that ends the encode with `J2kError::Cancelled` once set. |

`GeneralEncodeLayers` gives the quality layers by coding
passes, by `Bytes` or `MillibitsPerSample`, or by `PsnrMillidecibels`. A size
counts the whole codestream with that layer as its last, and is never exceeded;
one that the headers alone exceed is `J2kError::LayerTargetTooSmall`. A peak
signal-to-noise ratio is met as the encoder estimates it, without decoding: a
decoder may fall short, most in smooth images, and the [general encoding
guide](general-encode.md#layers-of-a-target-quality) says by how much. One that
every coding pass does not reach is `J2kError::LayerTargetTooHigh`. One number
sets the size or quality of a codestream of one layer. More than one with HT
code-blocks gives some of them several HT sets, which cost bytes and which few
decoders read: see [HT code-blocks in several
layers](general-encode.md#ht-code-blocks-in-several-layers).

`GeneralEncodeMarkers::with_part2` takes a `GeneralEncodePart2`: component
stages or a DC offset for each component, and for each a point transform, a
deadzone or a trellis, a decomposition into sub-bands and a wavelet kernel.
`GeneralEncodeDecomposition::sub_band_gains` tells the sub-bands, each of which
needs a step where steps are not derived. `general_encode_decorrelation` derives an array for a
component stage from an image, and `general_encode_component_depths` tells the
depths of the components that the stages leave to be coded, by which steps are
chosen. The codestream is then one of ISO/IEC 15444-2, which few decoders read
and which no JP2, JPH or Motion JPEG 2000 file holds. [Part 2
encoding](part2-encoding.md) has the parameters, the errors that they cause and
what may stand beside them.

A limit that an image exceeds is `J2kError::LimitExceeded` with the field's
name. Both limits default to unlimited. `encode_general_into` appends to a
`Vec<u8>`, which keeps what it held if the encode fails. The
[general encoding guide](general-encode.md) has each parameter's range, the use
of storage and threads, and what has been checked independently.
`encode_general_file` puts the same codestream in a
[JP2 or JPH file](file-writing.md).

## Features, layers and local API reference

The facade defaults to `std`; these application examples use that configuration
on the host target. `parallel` and `simd` also enable `std` and retain serial
or scalar fallbacks. `--no-default-features` is a library compilation contract,
not a claim that every documented codec route works without `std`: the selected
algorithmic encode/decode and resource APIs have narrower availability.
No browser or cross-target execution is established by these host examples.

Generate the local reference from the source checkout:

```sh
cargo doc --locked --lib --no-deps -p emuella-j2k -p emuella-j2k-core -p emuella-j2k-codestream -p emuella-j2k-container
```

Open `target/doc/emuella_j2k/index.html` (or the equivalent beneath
`CARGO_TARGET_DIR`). Its application links lead to re-exported defining-core
contracts. [Architecture](architecture.md) describes crate ownership. This
local generation route makes no hosted-docs availability claim.

## Compatibility and specialised API

The facade re-exports an explicit list; nothing reaches it by glob. Besides the
operation table, it exports these specialised groups. None of them broadens
supported profiles, and ordinary applications do not need them.

| Group | Exports |
|---|---|
| Caller decode budgets | `DecodeLimits`, carried by `DecodeOptions::limits`, `PartialDecodeOptions::limits` and the `InspectOptions::limits` pre-flight check |
| Resource-bounded lossless encode (`std`) | `lossless_encode_requirements`, `lossless_bypass_encode_requirements`, `encode_with_limits`, `encode_lossless_bypass_with_limits`, `LosslessEncodeLimits`, `LosslessEncodeRequirements` |
| Reusable decode workspaces | `Part1DecodeWorkspace`, `decode_into_with_workspace`, `decode_partial_into_with_workspace`; with `std`, `Htj2kDecodeWorkspace` and `decode_htj2k_with_workspace` |
| Prepared Part 1 requests and positioned sources | `SourceDecoder`, `prepare_part1_decode`, `prepare_part1_decode_from_source`, `PreparedPart1Decode`, `execute_prepared_part1_decode`, `Part1ExecutionOptions`, `Part1DecodeWork`, `Part1ComponentDecodeRequest`, `TileRegionRequest`, `inspect_part1_source`, `Part1SourceInspection`, `Part1SourceIndex`, `Part1SourceIndexLimits`, `CodestreamSource`, `SliceSource`, `SourceError`, `SourceErrorKind`, `SourceMetrics` |

`decode_htj2k_with_workspace` keeps its signature and output, but no route
it serves retains block storage since the native HTJ2K routes retired, so
`Htj2kDecodeWorkspace` holds nothing and its `coefficient_len` and
`scratch_len` return zero. A component request for a raw HTJ2K codestream or
JPH file that the retired routes refused as unsupported is served as `decode`
serves it on the general Part 1 path
([HTJ2K decoding](decoding-profiles.md#htj2k-decoding-and-support-admission)).

The facade does not export the `codestream` or `container` modules, the
entropy-coding and transform crates or their other types, profiling diagnostics,
stage timings, execution-tuning policies or test fixtures. Prepared execution
uses the default policy and reports only `Part1DecodeWork` counters.
`emuella-j2k-core`, `emuella-j2k-codestream` and the other lower-layer crates
are implementation crates whose APIs follow the facade's needs and can change
in any release. Depend on them directly only for lower-layer work, pinned to
an exact version.

The reviewed facade surface, with every reachable field, method and trait
implementation, is recorded in the
[public API snapshot](emuella-j2k-public-api.txt). The canonical gate fails
when that surface changes without a reviewed snapshot update or names an item
the facade does not export.

Types expected to grow are `#[non_exhaustive]`:

- enums `J2kError`, `UnsupportedFeature`, `SupportStatus`, `InputFormat`,
  `CodestreamKind`, `OutputFormat`, `ColorModel`, `WaveletTransform`,
  `EntropyCoder`, `MetadataKind`, `EncodeQuality`, `Part2Extension` and
  `SourceErrorKind`: give an exhaustive `match` a wildcard arm;
- options and limits `DecodeOptions`, `InspectOptions`, `PartialDecodeOptions`,
  `DecodeLimits`, `EncodeOptions`, `Htj2kEncodeOptions`, `Htj2kLossyEncodeOptions`,
  `Part1ExecutionOptions`, `LosslessEncodeLimits` and `Part1SourceIndexLimits`:
  start from `Default::default()` or `Htj2kLossyEncodeOptions::new`, then use
  the `with_<field>` setters or assign the public fields;
- the `GeneralEncode` types: start from `new` or `Default::default()` in the
  same way, and give a `match` on one of the enums a wildcard arm.
  `GeneralEncodeRequirements` is only returned;
- `SourceError`: source implementations construct it with `SourceError::new`;
- returned records `Metadata`, `CodestreamInfo`, `Part2Info`,
  `Part2MarkerSegment`, `ContainerInfo`,
  `DecodeShape`, `ComponentInfo`, `Part1SourceInspection`, `Part1DecodeWork`,
  `LosslessEncodeRequirements` and `SourceMetrics`: read their fields; callers
  do not construct them, except that a source implementation may start
  `SourceMetrics` from `Default::default()`.

`ImageInfo`, `SampleFormat`, `Region`, `TileSize`, `TileSelection`, `TileGrid`,
`Part1ComponentDecodeRequest`, `TileRegionRequest` and the remaining enums are
fixed value types.

`SampleFormat` stores each sample in `bytes_per_sample()` bytes, the
precision rounded up to whole bytes, in its declared byte order; signed
samples are sign-extended to that width. Named constants cover 8, 16 and 32
bits (`U8`, `U16_LE`, `I16_BE`, `U32_LE`, `I32_BE` and so on); other
precisions come from `SampleFormat::with_byte_order`. Native component decode
returns up to 32-bit samples through the
[general Part 1 path](decoding-profiles.md#general-part-1-component-decode).
