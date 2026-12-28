# emuella-j2k-capi

Experimental C ABI that decodes raw JPEG 2000 Part 1 and HTJ2K codestreams, and
JP2 and JPH files, from positioned sources, reads the metadata of those files,
and encodes caller-owned planes to all of them. Any thread can ask such a decode
or encode to stop. It also describes and writes [JPX files](#jpx-files), and
decodes their layers and the pictures that they make together, and reads and
writes [Motion JPEG 2000 files](#motion-jpeg-2000-files).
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

`python scripts/check-c-api-windows.py` does the same on Windows x86-64 with
Visual Studio's compiler, and links with the import library
`emuella_j2k_capi.dll.lib` or the static library `emuella_j2k_capi.lib`. A program
that links the static library also needs `kernel32.lib`, `ntdll.lib`,
`userenv.lib`, `ws2_32.lib` and `dbghelp.lib`, and the dynamic C runtime (`/MD`).

Keep the header and both libraries from the same 0.1.0 archive together.
`python3 scripts/package-c-library.py` builds one from source. Its
`pkg-config` file lets you compile a program on Linux with

```sh
export PKG_CONFIG_PATH=/path/to/archive/lib/pkgconfig
cc program.c $(pkg-config --cflags --libs emuella-j2k-capi)
```

For shared linking, make the archive's `lib` directory available to the
loader. For static linking, select `lib/libemuella_j2k_capi.a` explicitly
and add the system libraries from `Libs.private` in
`lib/pkgconfig/emuella-j2k-capi.pc`. Using `pkg-config --static --libs`
alone can still select the shared library.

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
  which makes it the size of rayon's current pool. The thread cap is 64.

The 16 slots limit explicit selections only. A zero count selects all
components even when there are more than 16. A slot can name a component
with index 16 or higher. The container request uses the same rule.

`emuella_j2k_general_decoder_describe` returns an `EmuellaJ2kInspection` whose
image and component descriptors are those `emuella_j2k_general_decode` would
produce, without reading the source. `emuella_j2k_general_decode` returns an
`EmuellaJ2kImage`; read it with the existing descriptor and copy functions by
output position. Components may differ in size, precision and signedness. A
sample occupies its precision rounded up to whole bytes, in the byte order its
descriptor reports. Size each plane from its component descriptor. The
image-level sample fields do not describe every plane of a mixed image.
A general decoder needs no caller workspace and may serve concurrent calls.
A decode on more than one thread may invoke the source callback concurrently
within one call. Destroy the decoder with `emuella_j2k_general_decoder_destroy`.

For work counters, replace a call to `emuella_j2k_general_decode` with
the following call. Pass a live cancellation handle in place of the first
`NULL` to enable cancellation.

```c
EmuellaJ2kGeneralDecodeWorkV0 work;
EmuellaJ2kImage *image = NULL;
EmuellaJ2kStatus status = emuella_j2k_general_decode_with_work(
    decoder, &request, NULL, &image, &work, NULL);
if (status == EMUELLA_J2K_STATUS_OK) {
    /* Read work.code_blocks_decoded and copy the desired output planes. */
    emuella_j2k_image_destroy(image);
}
```

The ten counters describe that request, including reconstruction
dependencies. Failure leaves `work` untouched. General images carry no
regional allocation or workspace report. Calling
`emuella_j2k_image_decode_work` on one still returns `UNSUPPORTED`
and preserves its destination.

The native gate generates its reversible-MCT codestream from the existing
project-authored `native_planes::reversible_mct_region_fixture` and checks each
requested RGB sample against its independent arithmetic oracle. Both native
languages test reordered planes, row padding, invalid bounds, reuse and MCT
work counts. Rust tests also compare combined work with all three individual
component calls and contain an injected panic through the new entry point.
The fixture generator also writes two project-authored general codestreams and,
for each mirrored request, the in-memory facade's packed planes and component
descriptors and the positioned facade's work counters. Both native languages
compare every field and padded copy against those results.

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
the format, the facade's rendering support classification and any refused
feature, the codestream count, and any stored capture and default display
resolution from the Resolution box. Each resolution is a vertical and
horizontal numerator, denominator and decimal exponent, in grid points per
metre. `emuella_j2k_container_decoder_rendered_shape` reports the whole-image
rendered width, height, codestream, colour and output channel counts, and
colour model.

Use `emuella_j2k_container_decoder_file_type` for the original four-byte
brand and `compatible_brand_count`. Provide four bytes per entry to
`emuella_j2k_container_decoder_copy_compatible_brands`. Compare those bytes
by length, including any spaces and NULs. Both calls work on either kind
of container decoder without further reads. A short buffer is unchanged.

A JPX file listing `jp2 ` compatibility can open as JP2. When there are
several contiguous codestreams, `codestream_count` reports them and only
the first is accessible, in component mode. The in-memory inspector can
classify the first image as supported even when the positioned inspector,
rendered shape query and decode all refuse presentation of that file.
Use `emuella_j2k_container_decoder_rendered_shape` for a whole-image
rendering check. To inspect departures or choose a layer, open the
[JPX reader](#jpx-files) explicitly and select a zero-based layer with
`emuella_j2k_jpx_file_decode_layer`.
The native test `test_jpx_ordinary_boundary` reads the first codestream
and selects the second layer of the same file through those two APIs.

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
  facade's rendered partial decode, which serves the files that it renders whole.

`emuella_j2k_container_decoder_describe` describes component-mode output
without decoding and continues to refuse rendered requests. To plan a whole
or partial rendering, call
`emuella_j2k_container_decoder_describe_rendered(decoder, &request, icc, &inspection, &error)`
with the same rendered request and optional ICC options as the decode.
Both kinds of decoder answer without source reads or pixel reconstruction.
A successful description cannot rule out packet damage or invalid palette
indices.

Use `emuella_j2k_inspection_image_info` and `emuella_j2k_inspection_color_model`
for the window and colour model. Read each output channel's precision, sign,
byte order and geometry with `emuella_j2k_inspection_component_info`. For
example, 8-bit red, green and blue can be followed by 12-bit opacity. In
`EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED` the colours already include
the opacity factor. Release the handle with `emuella_j2k_inspection_destroy`.

`emuella_j2k_container_decode` returns an `EmuellaJ2kImage` that the existing
accessors and copy functions read. A rendered channel's `source_component` is
`EMUELLA_J2K_SOURCE_COMPONENT_NONE`, and `emuella_j2k_image_color_model`
reports the image's colour model. A container decoder may serve concurrent
calls. Destroy it with `emuella_j2k_container_decoder_destroy`.

`emuella_j2k_error_unsupported_feature` reports which feature an
`EMUELLA_J2K_STATUS_UNSUPPORTED` refusal names, such as
`EMUELLA_J2K_FEATURE_COLOR_MODEL` for a restricted ICC profile that cannot be
rendered; such a file still decodes in component mode.

`emuella_j2k_error_allocation_failed` tells whether an
`EMUELLA_J2K_STATUS_RESOURCE_LIMIT` failure is about storage that could not be
had, rather than a limit that the options state. A size that overflows is
`EMUELLA_J2K_STATUS_INVALID_INPUT`, as damaged input is. The error-handling
guide says [which allocations are
checked](../../docs/error-handling.md#storage-that-cannot-be-had).

### Files read on demand

`emuella_j2k_container_decoder_create_positioned` opens the same handle without
reading the whole file. It reads the headers of the top-level boxes, the few
boxes that describe the image, and the headers of the codestream. Each decode
then reads the packets of the tiles that it needs, so a file of any length can
be opened. Everything else about the handle is as above, with these
differences:

- the source must stay valid and unchanged until the decoder is destroyed, and
  concurrent requests may call its callback concurrently;
- `EmuellaJ2kBoxLimitsV0` limits the boxes in the file, with those in its JP2
  Header box and the compatible brands of its File Type box, and the bytes kept
  of their contents. `EmuellaJ2kSourceIndexOptionsV0` limits the headers of the
  codestream. Null sets the facade's defaults for either. Too many boxes or bytes fail
  with `EMUELLA_J2K_STATUS_RESOURCE_LIMIT`;
- a file whose codestream the general decoder does not admit is refused here,
  where the decoder in memory opens it and refuses each request; and
- damage in the packets of an HTJ2K codestream fails the request that reads
  them. In memory, creation finds it.

### ICC profiles

A rendered request serves the ICC profiles that Part 1 admits, and refuses any
other. `emuella_j2k_container_decode_with`,
`emuella_j2k_container_decoder_describe_rendered` and
`emuella_j2k_container_decoder_rendered_shape_with` take an
`EmuellaJ2kIccOptionsV0`, whose `any_profile_intent` lets the facade render
through every profile that it can evaluate, with the intent that is named. Set
`black_point_compensation` to one to map the profile's black to black. A region,
tile or reduction takes the options as the whole image does. Beside a request in
component mode, an intent fails with `EMUELLA_J2K_STATUS_INVALID_ARGUMENT`.

### Metadata

`emuella_j2k_file_metadata_read` reads the XML, UUID, UUID Info and Intellectual
Property boxes of a JP2 or JPH file into an `EmuellaJ2kFileMetadata`, within an
`EmuellaJ2kBoxLimitsV0`. The handle keeps nothing of the source.
`emuella_j2k_file_metadata_count` gives the number of boxes and
`emuella_j2k_file_metadata_info` the kind, place and sizes of one, by the
`EMUELLA_J2K_METADATA_*` numbers that writing a file takes.
`emuella_j2k_file_metadata_copy_data` copies its contents and
`emuella_j2k_file_metadata_copy_ids` its identifiers of 16 bytes, whole or not
at all. A URL is not terminated by a zero byte. The contents are the file's, and
the library checks no XML and opens no URL. Destroy the handle with
`emuella_j2k_file_metadata_destroy`.

`emuella_j2k_file_icc_profiles_read` reads the ICC profiles of the file's Colour
Specification boxes the same way, into an `EmuellaJ2kFileIccProfiles` and within
the same limits. `emuella_j2k_file_icc_profiles_count` gives their number, zero
for a file without one, `emuella_j2k_file_icc_profiles_info` the box, method and
bytes of one, and `emuella_j2k_file_icc_profiles_copy_data` copies the bytes as
the file has them. The library does not parse them, so a profile that is damaged,
or that no rendering takes, is given too. Destroy the handle with
`emuella_j2k_file_icc_profiles_destroy`. For a file in memory, give a source whose
callback copies from that memory. A JPX file gives its profiles with
`emuella_j2k_jpx_file_copy_color`.

## JPX files

`emuella_j2k_jpx_file_create_positioned` opens an `EmuellaJ2kJpxFile`. It reads
the whole file once, and nothing uses the source afterwards.
`EmuellaJ2kJpxFileOptionsV0` limits the bytes of the file, the number of its boxes
and the bytes that are joined from parts of boxes. A JPX file that lists `jp2 `
opens with the JP2 decoder above too. That gives its first image, and only as
components where the file has several codestreams, and does not say when the file
breaks a rule of JPX. Choose this reader for a file that may be JPX.

Opening a file fills in an `EmuellaJ2kJpxFileInfoV0`. **Look at its
`departure_count`.** When it is not zero, the file breaks as many
[rules](../../docs/jpx.md#departures), and what it gives may not be what its
writer meant. `emuella_j2k_jpx_file_departure` says which rules, and
`emuella_j2k_jpx_file_copy_departure_message` says it in words.

Every other count is the length of a list. A list function takes the first entry
and the number of entries that it is to write, and writes all of them or none:

| Function, `emuella_j2k_jpx_file_` | What an entry is |
|---|---|
| `requirement` | a feature that the file says a reader needs |
| `codestream`; `fragment`, `component_format`, `palette_column`, `component_mapping` of one | a codestream with its header; its parts, component formats, palette and mapping |
| `layer`; `layer_codestream`, `color`, `channel_definition`, `registration`, `pixel_format` of one | a compositing layer; its codestreams, colours, channels, places and number formats |
| `extension`; `group` of one | what a layer extension repeats |
| `instruction_set`; `instruction` of one | how layers are put on the canvas, and for how long |
| `metadata`; `entities` of one | a box that says something of the file or of a part of it; what an association is about |
| `data_reference` | another file |

Functions with `copy_` in their name copy bytes, whole or not at all, and the
structure has their number. The comments of the header say what each field and
each number means.

`emuella_j2k_jpx_file_read_codestream` gives one codestream as an
`EmuellaJ2kEncoded`, which every raw decoder here reads.
`emuella_j2k_jpx_file_decode_layer` gives one rendered layer as an
`EmuellaJ2kImage`. `emuella_j2k_jpx_frames_create` begins a presentation: thread
zero is the composition alone, and the others, up to `presentation_thread_count`,
add what the extensions repeat. `emuella_j2k_jpx_frames_next` gives its next
picture, with its times in milliseconds, and success with a null
image after the last. A composition can repeat for ever, so there need not be a
last one.

The images, the bytes and the presentations stay valid after the file is
destroyed. A file may serve concurrent calls, and calls on one presentation wait
for one another. None can be cancelled. Destroy the handles with
`emuella_j2k_jpx_file_destroy` and `emuella_j2k_jpx_frames_destroy`.

```c
EmuellaJ2kJpxFile *file = NULL;
EmuellaJ2kJpxFrames *frames = NULL;
EmuellaJ2kJpxFileInfoV0 info;
if (emuella_j2k_jpx_file_create_positioned(&source, NULL, &file, &info, &error) !=
    EMUELLA_J2K_STATUS_OK)
  return report(error);
if (info.departure_count != 0)
  warn_of_departures(file, info.departure_count);
if (emuella_j2k_jpx_frames_create(file, 0, NULL, NULL, NULL, &frames, &error) !=
    EMUELLA_J2K_STATUS_OK)
  return report(error);
for (;;) {
  EmuellaJ2kImage *image = NULL;
  EmuellaJ2kJpxFrameInfoV0 frame;
  if (emuella_j2k_jpx_frames_next(frames, &image, &frame, &error) !=
      EMUELLA_J2K_STATUS_OK)
    return report(error);
  if (image == NULL)
    break;
  show(image, frame.has_duration ? frame.duration : 0);
  emuella_j2k_image_destroy(image);
}
emuella_j2k_jpx_frames_destroy(frames);
emuella_j2k_jpx_file_destroy(file);
```

### Writing them

`emuella_j2k_jpx_write` writes the JPX file that an `EmuellaJ2kJpxContentsV0`
describes, as an `EmuellaJ2kEncoded`. The codestreams come from the encoder here
or from anywhere else, Part 2 included, and are kept as they are. One codestream
and a colour are enough, and everything else is a list that may be empty. The
library makes [what the description leaves out](../../docs/jpx.md#writing-a-file),
such as the headers of codestreams.

```c
EmuellaJ2kJpxCodestreamSourceV0 streams[2] = {{first, first_bytes, NULL, 0},
                                              {second, second_bytes, NULL, 0}};
EmuellaJ2kJpxColorV0 srgb = {sizeof(srgb), EMUELLA_J2K_ABI_VERSION};
srgb.method = EMUELLA_J2K_JPX_COLOR_ENUMERATED;
srgb.space = 16;
srgb.approximation = 1;
EmuellaJ2kJpxColorSourceV0 color = {&srgb, NULL};
EmuellaJ2kJpxLayerHeaderV0 layer = {sizeof(layer), EMUELLA_J2K_ABI_VERSION};
layer.colors = &color;
layer.color_count = 1;
EmuellaJ2kJpxContentsV0 contents = {sizeof(contents), EMUELLA_J2K_ABI_VERSION};
contents.codestreams = streams;
contents.codestream_count = 2;
contents.default_layer_header = &layer;
EmuellaJ2kEncoded *file = NULL;
if (emuella_j2k_jpx_write(&contents, &file, &error) != EMUELLA_J2K_STATUS_OK)
  return report(error);
```

A colour, an instruction and its set, an entity and a metadata box are the
structures that reading fills in, so those of one file can go into another. A
colour states its `approximation`, which is 1 for an exact one. All lists together
have at most `EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES` entries, each counted as often as
something names it, and groups of codestreams are at most 32 deep.

Every structure, list and byte that a description names must stay valid and
unwritten until the call returns, and nothing uses it afterwards. The whole file
is checked before it is given, and a refusal gives none of it.

## Motion JPEG 2000 files

`emuella_j2k_mj2_movie_create_positioned` reads a [Motion JPEG 2000
file](../../docs/motion-jpeg-2000.md) once, keeps its bytes, and gives an
`EmuellaJ2kMj2Movie`. `emuella_j2k_mj2_movie_info` has the number of tracks, and
`emuella_j2k_mj2_movie_track` describes them, with the `id` that every other
function takes. `emuella_j2k_mj2_movie_decode` decodes a frame or a field of one,
with the request and the ICC options of a JP2 file, and
`emuella_j2k_mj2_movie_sample_at` finds the sample that a track shows at a time.

```c
EmuellaJ2kMj2Movie *movie = NULL;
if (emuella_j2k_mj2_movie_create_positioned(&source, NULL, &movie, &error) !=
    EMUELLA_J2K_STATUS_OK)
  return report(error);
EmuellaJ2kContainerDecodeRequestV0 request = {sizeof(request), EMUELLA_J2K_ABI_VERSION};
request.mode = EMUELLA_J2K_DECODE_MODE_RENDERED;
request.window = EMUELLA_J2K_WINDOW_IMAGE;
/* What track 1 shows two and a half seconds after the start. */
EmuellaJ2kMj2PresentedV0 shown;
emuella_j2k_mj2_movie_sample_at(movie, 1, 5, 2, &shown, &error);
if (shown.is_shown) {
  EmuellaJ2kImage *image = NULL;
  emuella_j2k_mj2_movie_decode(movie, 1, shown.sample.index,
                               EMUELLA_J2K_MJ2_PICTURE_FRAME, &request, NULL, &image, &error);
  /* Copy the planes, and emuella_j2k_image_destroy(image). */
}
emuella_j2k_mj2_movie_destroy(movie);
```

`emuella_j2k_mj2_movie_sample` describes samples in decoding order, and
`emuella_j2k_mj2_movie_copy_samples` copies the bytes of a run of them: audio is
given as it is in the file, and a frame as the boxes of its codestreams. The boxes
of the movie are read again in every call, so ask for a long list in few parts. A
handle is immutable, and any number of threads may use it at once.

### Writing them a frame at a time

An `EmuellaJ2kMj2Writer` is a file that is being written. Each function that adds
to it takes a writer, whose callback gets what the call adds at the next offsets of
the file. No frame is kept, and nothing that was written changes later, so a file
may be longer than memory and go to a pipe.

```c
EmuellaJ2kWriterV0 writer = {sizeof(writer), EMUELLA_J2K_ABI_VERSION};
writer.context = file;
writer.write = append;
EmuellaJ2kMj2WriteOptionsV0 options = {sizeof(options), EMUELLA_J2K_ABI_VERSION};
options.timescale = 1000;
EmuellaJ2kMj2Writer *movie = NULL;
emuella_j2k_mj2_writer_create(&writer, &options, &movie, &error);

EmuellaJ2kFileOptionsV0 color = {sizeof(color), EMUELLA_J2K_ABI_VERSION};
color.format = EMUELLA_J2K_FORMAT_JP2;
color.color = EMUELLA_J2K_FILE_COLOR_SRGB;
EmuellaJ2kMj2VideoOptionsV0 video = {sizeof(video), EMUELLA_J2K_ABI_VERSION};
video.file = &color;
video.timescale = 25;
uint32_t track = 0;
emuella_j2k_mj2_writer_add_video_track(movie, &video, &track, &error);
for (/* each frame */)
  emuella_j2k_mj2_writer_encode_frame(movie, &writer, track, &image, NULL, NULL, NULL,
                                      cancel, 1, &error);
status = emuella_j2k_mj2_writer_finish(movie, &writer, &error);
emuella_j2k_mj2_writer_destroy(movie);
```

`emuella_j2k_mj2_writer_write_frame` adds a frame that is already encoded, and
`emuella_j2k_mj2_writer_write_audio` samples of a track that
`emuella_j2k_mj2_writer_add_audio_track` made. `emuella_j2k_mj2_writer_set_edits`
says when a track shows its media.

Check every status. A call that is refused or cancelled passes nothing on and
leaves the file as it was, so the next one may put it right. After a callback that
returns non-zero, `EMUELLA_J2K_STATUS_WRITER_IO`, only
`emuella_j2k_mj2_writer_destroy` is left, and what was written is to be discarded.
The file is whole only once `emuella_j2k_mj2_writer_finish` has succeeded. One call
at a time may use the handle, and another is refused, not kept waiting.

## Cancellation

`emuella_j2k_cancel_create` makes an `EmuellaJ2kCancel`. Give it to
`emuella_j2k_general_decode_cancellable`, `emuella_j2k_container_decode_with`,
`emuella_j2k_encode_cancellable` or `emuella_j2k_mj2_writer_encode_frame`, and
call `emuella_j2k_cancel_request` from any other thread, or from a source
callback, to stop every operation that has it. Each of them returns
`EMUELLA_J2K_STATUS_CANCELLED` at its next tile or code-block and gives no image
or bytes; its decoder can be used again. One that was almost complete may still
succeed. A source read that is waiting is not interrupted.

The request stays until `emuella_j2k_cancel_reset`, for which no operation that
has the handle may be running. Destroy the handle with
`emuella_j2k_cancel_destroy` once every call that has it has returned.

```c
/* On the thread that decodes. */
status = emuella_j2k_container_decode_with(decoder, &request, NULL, cancel,
                                           &image, &error);
if (status == EMUELLA_J2K_STATUS_CANCELLED) { /* Nobody wants it now. */ }

/* On any other. */
emuella_j2k_cancel_request(cancel);
```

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
  separation, quantisation and guard bits, a coding of its own, and a region of
  interest, which is a rectangle or a mask of its samples;
- `EmuellaJ2kEncodeOptionsV0` gives the coding of the other components, tiles,
  progression order, component transform and tile-parts, and a digital cinema
  profile with its frame rate, which the codestream must then meet;
- `EmuellaJ2kEncodeMarkersV0` gives progression order changes, comments, quality
  layers, packet markers and length markers;
- `EmuellaJ2kEncodeControlV0` gives the working-memory and output limits and the
  thread count; and
- `EmuellaJ2kFileOptionsV0` asks for a JP2 or JPH file with its colour, palette,
  channels, resolutions and metadata boxes. A JPH file may have its colour as the
  [code points](../../docs/colour-code-points.md) of Rec. ITU-T H.273, with
  `EMUELLA_J2K_FILE_COLOR_PARAMETERIZED`. Null gives a raw codestream.

A quantisation step is an exponent and a mantissa. For a step of
`EMUELLA_J2K_QUANTIZATION_SCALAR_DERIVED` of a size in sample values, take what
`emuella_j2k_encode_step_derived_for_size` gives. It is the step nearest to that
size at the finest level, before the gain of the sub-bands there. The other levels
follow from it, each coarser one with half the size, and the step that is written
is that of LL. For 8 bits and 5 levels, a size of 0.5 gives exponent 13 and mantissa
0. A size that no exponent reaches fails with
`EMUELLA_J2K_STATUS_INVALID_ARGUMENT`.

Set every structure to zero, then set its `struct_size` and `abi_version`, and
then what is wanted. A null `EmuellaJ2kEncodeCodingV0` gives the facade's
defaults, but a coding that is given states all of its fields, so zero
decomposition levels means none. Array elements without a `struct_size` have
fixed layouts. The header documents every field and what zero means there, and
the repository records of
[general encoding](../../docs/general-encode.md) and
[file writing](../../docs/file-writing.md) describe what is admitted.
`struct_size` is also the distance from one component to the next, so every
element of the array must have the size of the first. A caller built with an
earlier header gives the smaller sizes of that header, and has no region, no
profile and no extensions of Part 2.

`emuella_j2k_encode_requirements` takes the same image, options and markers, and
reports the samples, code-blocks and working memory of the encode. It does not
read the samples, so their pointers and sizes need not be known yet.
`emuella_j2k_wrap_codestream` writes a file around a codestream that exists
already, unchanged.

### The extensions of Part 2

`part2` of `EmuellaJ2kEncodeMarkersV0` names an `EmuellaJ2kEncodePart2V0` with
the [extensions of ISO/IEC 15444-2](../../docs/part2-encoding.md) that the encode
uses: DC offsets, a place for the bit-plane bypass to start, stages that make the
components of the image from those of the codestream, and for each component a
point transform, deadzones, trellis coded quantisation, a decomposition and a
wavelet kernel. This one splits a component along its rows alone:

```c
uint8_t splits[] = {EMUELLA_J2K_SPLIT_HORIZONTAL, EMUELLA_J2K_SPLIT_HORIZONTAL};
EmuellaJ2kEncodeDecompositionV0 rows = {sizeof(rows), EMUELLA_J2K_ABI_VERSION};
rows.splits = splits;
rows.split_count = 2; /* As many as the coding has levels. */
EmuellaJ2kEncodePart2ComponentV0 own = {sizeof(own), EMUELLA_J2K_ABI_VERSION};
own.decomposition = &rows;
EmuellaJ2kEncodePart2V0 part2 = {sizeof(part2), EMUELLA_J2K_ABI_VERSION};
part2.components = &own;
part2.component_count = 1;
EmuellaJ2kEncodeMarkersV0 markers = {sizeof(markers), EMUELLA_J2K_ABI_VERSION};
markers.part2 = &part2;
```

`EmuellaJ2kEncodeNumbersV0` gives the numbers of an array in the type that its
`kind` names, which the codestream then holds. `emuella_j2k_encode_sub_band_gains`
says how many steps and deadzones a decomposition needs, and by how much each step
grows; `emuella_j2k_encode_component_depths` says how deep the components of the
codestream are under component stages, on which the steps depend; and
`emuella_j2k_encode_decorrelation` derives the arrays for one stage from the image.

Give `max_working_bytes` more than the `working_bytes` of the requirements, which
leaves out coded bytes and the marker segments and arrays of component stages. A
JP2, JPH or Motion JPEG 2000 file refuses the extensions. Encode a raw codestream
and put it in a file with [`emuella_j2k_jpx_write`](#writing-jpx-files).

### What an encode gives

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
encode beyond a limit, or without the storage that it needs, with
`EMUELLA_J2K_STATUS_RESOURCE_LIMIT`. The planes and everything else that a call
names stay the caller's: they must stay unwritten until the call returns, and
the library keeps no pointer to them afterwards.

The fixture generator encodes project-authored images with the in-memory facade,
and both native languages describe the same images to the C ABI and compare
the bytes: greyscale with every default, tiled and layered RGBA in JP2 with
markers and metadata, signed HTJ2K in JPH, a palette, a wrapped codestream,
regions of interest and a cinema profile. They also read a JPH file with every
kind of metadata and an ICC profile that only an intent renders, on demand, and
compare the rendering with the facade's.
