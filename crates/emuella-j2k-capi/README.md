# emuella-j2k-capi

Experimental C ABI that decodes raw JPEG 2000 Part 1 and HTJ2K codestreams, and
JP2 and JPH files, from positioned sources, and encodes caller-owned planes to
all of them.
The generated header in `include/emuella_j2k.h` is not yet an ABI-major-one
compatibility promise. See the repository C ABI safety contract for ownership,
threading and callback requirements.

The first part of the surface creates a decoder from a consumer-owned exact positioned
read callback, inspects reference-image and component geometry, reuses an
explicit workspace for single- or multi-component region decode, retains decoded bytes in an
immutable Rust-owned image, and copies rows into an explicitly sized consumer
buffer. Error status values are stable within this experimental header;
optional Rust-owned error handles provide a NUL-terminated UTF-8 diagnostic.
`emuella_j2k_error_message_size` includes that terminating NUL byte.

Use `emuella_j2k_decoder_create_indexed` to require reusable validated Part 1
headers across inspection and different windows. Supply positive
`max_header_bytes`, `max_markers` and `max_tile_parts` in
`EmuellaJ2kSourceIndexOptionsV0`, with its full `struct_size`, current
`abi_version` and zero `reserved`. Construction is lazy and reads no bytes at
creation; the first inspection or decode builds the index within those limits.
Exceeding a limit fails as `UNSUPPORTED`, with no fallback to repeated scanning.
The original `emuella_j2k_decoder_create` keeps its previous one-shot source
behaviour and admission. Only the indexed constructor promises retained headers.

Header-byte limits count compact retained marker bytes, excluding metadata and
allocator overhead; marker and tile-part ceilings separately bound metadata.
For example, an application can choose 16 MiB, 65,536 markers and 65,536 tile
parts. Source bytes remain immutable for the decoder lifetime. Index construction
validates headers, not complete packet support, and retains no compressed bodies
or image pixels. See the repository
[source-index contract and calibration](../../docs/part1-source-index.md).

All calls are synchronous. Output pointer locations must be writable and
mutually disjoint. Consumers must destroy every successfully returned decoder,
inspection, workspace, image and error exactly once, and must not use or destroy
a handle concurrently with its destruction. A decoder may serve concurrent
calls, but every active decode requires a different workspace. The source
context and bytes remain consumer-owned, stable and valid until decoder
destruction; its callback must be concurrency-safe and must not unwind or
retain the temporary destination.

`sh scripts/check-c-api.sh` regenerates and compares the header, checks the
shared-library symbol allow-list, and compiles, links and runs the C11 and C++17
consumers against both shared and static Linux x86-64 libraries. Each consumer
also drives one decoder concurrently from two threads with distinct workspaces
and outputs; its positioned callback proves that the operations overlap.

The additive `emuella_j2k_decode_components_region` request selects one through
four distinct component indices in caller order. All selected components share
one region, reduction and layer limit. Unused inline indices and reserved
fields must be zero. This four-component limit belongs to the ABI request,
not to the codec's admission rules. Existing single-component requests retain
their layout and behaviour. `emuella_j2k_image_component_info_at` and
`emuella_j2k_image_copy_component` index output positions; the legacy descriptor
and copy functions select output position zero. Image metadata reports the
selected component count. All output planes remain private until the complete
decode succeeds, including inverse RCT dependencies for reversible MCT.

Set `collect_work = 1` to retain an immutable `EmuellaJ2kDecodeWorkV0` snapshot
and obtain it through `emuella_j2k_image_decode_work`. Disabled collection
returns `UNSUPPORTED` without modifying the output descriptor. Work counters
include all reconstructed dependencies, including unrequested MCT components;
they use the codec's inexpensive `WorkCounters` mode, without detailed
per-block timing. Each successful call prepares one fresh regional plan.
Decoder reuse preserves source identity, and workspace reuse retains scratch.
The explicit indexed constructor additionally retains validated main/tile headers
and tile-part spans. Selected packet plans remain per request in both modes;
geometry and profile-validation work can still scale with total tile count.

`output_allocation_count` counts successful new C ABI output-plane buffer
reservation requests only. `output_allocation_bytes` is their total logical
length and `output_capacity_bytes` is their actual combined capacity. These
exclude descriptor vectors, plans, workspace, allocator metadata and consumer
copy buffers. They are not total allocator-call counts or process memory.
Workspace fields observe retained capacities after execution, including previous
calls, with sample-slot or byte units documented in the header. The complete
`workspace_retained_heap_bytes` includes private worker scratch; it is not
per-call allocation growth. Source callback bytes are deliberately measured by
the consumer, where overlapping calls can be attributed correctly.

## General decoder

`emuella_j2k_general_decoder_create` opens an `EmuellaJ2kGeneralDecoder` over
any raw Part 1 or HTJ2K codestream that the facade's general Part 1 path
admits. Opening reads the main header and every tile-part header once, within
the `EmuellaJ2kSourceIndexOptionsV0` ceilings, or within 16 MiB, 65,536 markers
and 65,536 tile-parts when `options` is null. A refused or damaged codestream
fails here with its typed status and no handle. Later requests read only the
tile-part payloads they need.

Each `EmuellaJ2kGeneralDecodeRequestV0` selects:

- a window: `EMUELLA_J2K_WINDOW_IMAGE`, `EMUELLA_J2K_WINDOW_REGION` with
  `x`, `y`, `width` and `height` relative to the image origin on the
  full-resolution reference grid, or
  `EMUELLA_J2K_WINDOW_TILE` with `tile_x` and `tile_y`; fields the window does
  not use must be zero;
- `discard_levels`, where zero is full resolution;
- up to `EMUELLA_J2K_GENERAL_COMPONENT_SLOTS` inline component indices in
  output order, where a zero `component_count` selects every component and
  unused slots must be zero;
- `max_quality_layers`, where zero decodes every layer;
- `EMUELLA_J2K_COMPONENT_DOMAIN_IMAGE` for reconstructed image components or
  `EMUELLA_J2K_COMPONENT_DOMAIN_CODESTREAM` for components before the inverse
  multiple-component transform; and
- `max_threads` and `max_output_samples`, where zero keeps the facade's
  default thread budget and its built-in sample ceiling. The default is one
  thread unless the library is built with the facade's `parallel` feature,
  which makes it the size of rayon's current pool.

`emuella_j2k_general_decoder_describe` returns an `EmuellaJ2kInspection` whose
image and component descriptors are those `emuella_j2k_general_decode` would
produce, without reading the source. `emuella_j2k_general_decode` returns an
`EmuellaJ2kImage`; read it with the existing descriptor and copy functions by
output position. Components may differ in size, precision and signedness. A
sample occupies its precision rounded up to whole bytes, in the byte order its
descriptor reports. General images carry no work observations, so
`emuella_j2k_image_decode_work` returns `UNSUPPORTED`. A general decoder needs
no workspace and may serve concurrent calls; a decode on more than one thread
may also invoke the source callback concurrently within one call. Destroy it with
`emuella_j2k_general_decoder_destroy`.

The native gate generates its reversible-MCT codestream from the existing
project-authored `native_planes::reversible_mct_region_fixture` and checks each
requested RGB sample against its independent arithmetic oracle. Both native
languages test reordered planes, row padding, invalid bounds, reuse and MCT
work counts. Rust tests also compare combined work with all three individual
component calls and contain an injected panic through the new entry point.
The fixture generator also writes two project-authored general codestreams and,
for each mirrored request, the in-memory facade's packed planes; both native
languages compare every general descriptor and padded copy with them.

## JP2 and JPH container decoder

`emuella_j2k_container_decoder_create` opens an `EmuellaJ2kContainerDecoder`
over a JP2 or JPH file. It reads the whole file once, with one positioned read
from offset zero, into Rust-owned memory and inspects it there; later calls
never use the source. A file longer than `max_file_bytes` in
`EmuellaJ2kContainerOptionsV0` fails with `EMUELLA_J2K_STATUS_RESOURCE_LIMIT`
before any read; a null `options` sets a 256 MiB ceiling. Raw codestreams and
other input fail with `EMUELLA_J2K_STATUS_UNSUPPORTED`; use the general decoder
for them. Damaged or truncated files fail here with their typed status.

`emuella_j2k_container_decoder_info` fills `EmuellaJ2kContainerInfoV0` with
the format, whether the facade can render the file and, if not, the refused
feature, the codestream count, and any stored capture and default display
resolution from the Resolution box. Each resolution is a vertical and
horizontal numerator, denominator and decimal exponent, in grid points per
metre. `emuella_j2k_container_decoder_rendered_shape` reports the whole-image
rendered width, height, codestream, colour and output channel counts, and
colour model.

An `EmuellaJ2kContainerDecodeRequestV0` has the general request's layout and
rules, with `mode` in place of the reserved byte:

- `EMUELLA_J2K_DECODE_MODE_COMPONENTS` decodes codestream components as the
  general decoder does, ignoring colour specification, palette and channel
  definitions; and
- `EMUELLA_J2K_DECODE_MODE_RENDERED` applies the file's colour, palette,
  component mapping and channel definitions, giving greyscale, RGB, RGBA or
  premultiplied RGBA output. The image window, no reduction and the image
  component domain request the whole rendered image; the facade refuses an
  explicit component selection there. A region, tile or reduction goes to the
  facade's rendered partial decode, which may refuse it.

`emuella_j2k_container_decoder_describe` describes component-mode output
without decoding. Rendered channels have no descriptors before decode, so a
rendered description request fails with `EMUELLA_J2K_STATUS_UNSUPPORTED`.
`emuella_j2k_container_decode` returns an `EmuellaJ2kImage` that the existing
accessors and copy functions read. A rendered channel's `source_component` is
`EMUELLA_J2K_SOURCE_COMPONENT_NONE`, and `emuella_j2k_image_color_model`
reports the image's colour model. A container decoder may serve concurrent
calls. Destroy it with `emuella_j2k_container_decoder_destroy`.

`emuella_j2k_error_unsupported_feature` reports which feature an
`EMUELLA_J2K_STATUS_UNSUPPORTED` refusal names, such as
`EMUELLA_J2K_FEATURE_COLOR_MODEL` for a restricted ICC profile that cannot be
rendered; such a file still decodes in component mode.

The fixture generator writes project-authored JP2 and JPH files for greyscale
with a Resolution box, 10-bit RGB, palette with component mapping, reordered
channel definitions with opacity and premultiplied opacity, HTJ2K in JPH and a
restricted ICC profile, and the in-memory facade's packed planes or refusal for
each mirrored request. Both native languages compare every descriptor, colour
model and padded copy, or the status and feature, with them.

## Encoding

`emuella_j2k_encode` encodes the caller's planes with the facade's general
encoder and returns an `EmuellaJ2kEncoded` that holds the whole codestream or
file. The bytes are those that the facade returns for the same parameters. All
structures but the image may be null:

- `EmuellaJ2kEncodeImageV0` gives the size and origin on the reference grid and
  an array of `EmuellaJ2kEncodeComponentV0`. Each component names its samples,
  the bytes from row to row and, for interleaved samples, from sample to sample,
  its precision of 1 to 27 bits and sign, and optionally its byte order,
  separation, quantisation and guard bits, and a coding of its own;
- `EmuellaJ2kEncodeOptionsV0` gives the coding of the other components, tiles,
  progression order, component transform and tile-parts;
- `EmuellaJ2kEncodeMarkersV0` gives progression order changes, comments, quality
  layers, packet markers and length markers;
- `EmuellaJ2kEncodeControlV0` gives the working-memory and output limits and the
  thread count; and
- `EmuellaJ2kFileOptionsV0` asks for a JP2 or JPH file with its colour, palette,
  channels, resolutions and metadata boxes. Null gives a raw codestream.

Set every structure to zero, then set its `struct_size` and `abi_version`, and
then what is wanted. A null `EmuellaJ2kEncodeCodingV0` gives the facade's
defaults, but a coding that is given states all of its fields, so zero
decomposition levels means none. Array elements without a `struct_size` have
fixed layouts. The header documents every field and what zero means there, and
the repository records of
[general encoding](../../docs/general-encode.md) and
[file writing](../../docs/file-writing.md) describe what is admitted.
Regions of interest, the digital cinema profiles and the extensions of Part 2
cannot be chosen from C yet.

`emuella_j2k_encode_requirements` takes the same image, options and markers, and
reports the samples, code-blocks and working memory of the encode. It does not
read the samples, so their pointers and sizes need not be known yet.
`emuella_j2k_wrap_codestream` writes a file around a codestream that exists
already, unchanged.

Read an `EmuellaJ2kEncoded` with `emuella_j2k_encoded_size` and
`emuella_j2k_encoded_copy`, which copies all of it or nothing, or have
`emuella_j2k_encoded_write` pass it to a callback in order, in pieces of at most
`max_piece_bytes`, by default 1 MiB. Pieces are parts of bytes that are already
in memory, not a streaming encoder. A non-zero status from the callback ends the
call with `EMUELLA_J2K_STATUS_WRITER_IO`. Destroy the handle with
`emuella_j2k_encoded_destroy`.

```c
EmuellaJ2kEncodeComponentV0 gray = {0};
gray.struct_size = sizeof(gray);
gray.abi_version = EMUELLA_J2K_ABI_VERSION;
gray.samples = samples; /* width * height bytes */
gray.sample_bytes = (size_t)width * height;
gray.stride_bytes = width;
gray.bits_per_sample = 8;

EmuellaJ2kEncodeImageV0 image = {0};
image.struct_size = sizeof(image);
image.abi_version = EMUELLA_J2K_ABI_VERSION;
image.width = width;
image.height = height;
image.components = &gray;
image.component_count = 1;

EmuellaJ2kEncoded *encoded = NULL;
EmuellaJ2kError *error = NULL;
EmuellaJ2kStatus status =
    emuella_j2k_encode(&image, NULL, NULL, NULL, NULL, &encoded, &error);
```

A description that is malformed or that the encoder refuses fails with
`EMUELLA_J2K_STATUS_INVALID_ARGUMENT` or `EMUELLA_J2K_STATUS_UNSUPPORTED`, a
sample outside its precision with `EMUELLA_J2K_STATUS_INVALID_INPUT`, and an
encode beyond a limit with `EMUELLA_J2K_STATUS_RESOURCE_LIMIT`. The planes and
everything else that a call names stay the caller's: they must stay unwritten
until the call returns, and the library keeps no pointer to them afterwards.

The fixture generator encodes project-authored images with the in-memory facade,
and both native languages describe the same images to the C ABI and compare
the bytes: greyscale with every default, tiled and layered RGBA in JP2 with
markers and metadata, signed HTJ2K in JPH, a palette, and a wrapped codestream.
