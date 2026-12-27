# C ABI design and safety contract

Status: implemented experimental major-zero boundary. Its generated header and
native checks on Linux and Windows x86-64 do not yet constitute an ABI-major-one
compatibility promise.

## Purpose

`emuella-j2k` needs a native boundary suitable for independently built C and
C++ consumers, first a read-only GDAL JPEG 2000 driver and now also programs
that encode. The boundary must preserve the codec's safe-Rust architecture,
support GDAL virtual I/O without materialising an entire NITF image segment, and
remain independently packageable from any one consumer.

This record fixes the ownership, threading, callback, error, panic, versioning
and unsafe-code rules that govern the implementation. The original design did
not fix function names, complete C structure layouts or build artefacts; the
implemented major-zero header now records those experimental details. They
become public compatibility commitments only after the major-one gates below.

## Decision

The project exposes a small experimental C ABI from a separate
`emuella-j2k-capi` crate. The ABI will call safe public facade operations and
does not duplicate codec behaviour. `emuella-j2k` provides the safe
source-backed inspection operation that reports raw Part 1 image geometry and
component descriptors without requiring a decode request. That operation is
codec-owned and reuses the codec's parser, admission and error behaviour; the C
API does not parse codestream markers itself. Pinned `cbindgen` produces the
public C header deterministically from explicitly C-compatible Rust
declarations. The installed C ABI, rather than Rust or C++ ABI, will be the
binary contract for consumers after major-one qualification.

The initial implementation was read-only and source-backed, and
[encoding](#encoding) was added to it later. The capabilities of the initial
implementation are:

- create a decoder over an immutable positioned-read source;
- discover raw Part 1 image and component properties;
- decode one admitted region/resolution request selecting one or several
  components with a reusable workspace;
- retain decoded samples in Rust-owned immutable image storage;
- copy a selected plane into a caller buffer; and
- return structured status and diagnostic information.

The implemented names and layouts are generated in
`crates/emuella-j2k-capi/include/emuella_j2k.h`. Opaque decoder, inspection,
workspace, image and error handles have distinct nominal types. Source and
decode-request inputs use `struct_size`, experimental ABI version zero and
zeroed reserved fields. Image and component descriptors carry their own size
and ABI version. `emuella_j2k_abi_version` and
`emuella_j2k_package_version` provide the minimal version queries. The source
callback, inspection, reusable-workspace component-region decode, immutable
image copy, opt-in work observations and owned diagnostic lifecycles comprise
the current surface.

One admitted reversible-MCT regional profile reconstructs the three required
component dependencies privately and returns only the single component named
by the existing request. The image continues to contain exactly one plane and
its descriptor retains that requested source-component identity. No ABI field,
ownership rule or publication sequence changes: the handle is published only
after all dependency reads, reconstruction and inverse RCT succeed.

The additive `EmuellaJ2kDecodeComponentsRequestV0` selects one through four
distinct indices in an inline array. The array avoids a new foreign-slice
operation. Count bounds are checked before slicing, unused slots and reserved
fields must be zero, and `collect_work` is zero or one. The four-component bound
is a C request limit, not new codec admission. One existing safe prepared plan
produces owned planar output in request order, reconstructing reversible-MCT
dependencies once. Indexed descriptor and bounded-copy operations address
output positions; the existing single-component request remains unchanged and
legacy image accessors address position zero. Failure never publishes a partial
image; rejected copies preserve destination bytes and row padding.

Optional per-image work observations use the facade's
`Part1ExecutionOptions::collect_work_counters` and immutable scalar
snapshots. They include unrequested reconstruction dependencies. Output
allocation observations count only successful C ABI output-plane reservation
requests and their logical bytes and actual capacities. They exclude all other
allocations and allocator metadata.
Workspace fields report retained capacities after the call, including earlier
reuse, rather than allocation counts or growth. Consumer callbacks own source
byte attribution. A reused decoder preserves source identity and a reused
workspace retains the general Part 1 path's coefficient planes and scratch,
which its fields report. The explicit indexed constructor also retains
validated header and tile-part metadata and bounded tile plans, which later
requests reuse; the plain decoder rebuilds them for each request. Observations
are local to one execution and do not use shared counter deltas that concurrent
calls could contaminate. Disabled collection returns `UNSUPPORTED` from the work
accessor without changing the caller's output descriptor.

Raw J2K is the first input route because it is a payload form delegated by a
NITF `IC=C8` image segment. The
[general raw-codestream amendment](#general-raw-codestream-admission) admits raw
HTJ2K codestreams through the facade's general Part 1 path, and the
[JP2 and JPH amendment](#jp2-and-jph-admission) admits those containers through
the facade's in-memory operations. The [encoding amendment](#encoding) admits
the facade's general encoder and file writer. Later amendments admit
[cancellation](#cancellation),
[JP2 and JPH files read on demand](#files-read-on-demand),
[any ICC profile](#icc-options), [metadata](#metadata),
[more encoding parameters](#cinema-profiles-and-regions-of-interest), the
[extensions of Part 2](#part-2-encoding) in an encode,
[JPX files](#jpx-files) and [Motion JPEG 2000 files](#motion-jpeg-2000-files).
Direct decode into foreign storage, asynchronous work and custom allocators are
later additive decisions.
The C ABI must not describe an input as supported merely because the Rust
inspector can parse it.

## General raw-codestream admission

This amendment authorises a separate general decoder handle over the facade's
`SourceDecoder`. It admits exactly the raw codestreams that the general Part 1
path admits, Part 1 and HTJ2K alike, and serves whole-image, region and
tile windows, resolution reduction, component selection in caller order, a
quality-layer limit and the image or codestream component domain. Each request
also carries the facade's output-sample ceiling and tile-thread bound.

The adapter calls only the facade's safe `open_with_limits`, `info`,
`component_info` and `decode_with_work` operations. Header and tile-part validation,
admission, request validation against the image, reconstruction and sample
formats remain facade-owned. The C request translates plain-data fields into
`PartialDecodeOptions` and itself rejects only non-zero reserved fields,
unknown enumeration values, window fields the selected window does not use,
and inline component slots beyond the stated count. Facade refusals reach the
existing status values through the generic error translation, under which an
error variant without a dedicated status reports `INTERNAL`.

The general and container V0 requests keep 16 explicit component slots.
A zero count selects all components irrespective of this bound. Index
values may exceed the slot count. The native GDAL driver uses the separate
four-component regional request. No current general caller needs a longer
explicit list.
An appended list would need new length and lifetime rules and explicit
agreement about which layout was read. Retain the current layout, with
compile-time checks on both arrays, until a larger explicit selection
is needed. Never reinterpret reserved words or trailing storage.

The handle is nominally distinct. The existing decoder, both constructors,
the region requests and their routes, outputs and work counters keep their
meaning. A general decoder holds no mutable request state, so concurrent
description and decode calls on one handle need no workspace; a thread bound
above one may also invoke the source callback from worker threads within one
call, which the concurrent-callback contract already requires consumers to
accept. Decoded images reuse the immutable Rust-owned image handle, its
descriptors and its copy operation, and carry no work observations.

`emuella_j2k_general_decode_with_work` accepts an optional cancellation
handle and an optional pointer to an `EmuellaJ2kGeneralDecodeWorkV0`.
It returns the ten execution counters that `SourceDecoder::decode_with_work`
measures. Zero means measured zero. The general decoder does not report
regional preparation, buffer reservation or workspace capacity, so these
fields are absent. The existing calls omit this report and
`emuella_j2k_image_decode_work` still returns `UNSUPPORTED` for every general
image without modifying its destination. The new report is disjoint,
caller-owned storage, written after successful reconstruction and image
validation. Any failure, including cancellation, leaves it untouched.

The amendment adds no raw operation and no prohibited construct. Its exports
delegate to the six existing raw-operation sites, and the reviewed inventory
grows only by those delegation entries. Inline component indices avoid any
foreign slice. Encoding, direct foreign output, asynchronous work, cancellation
across the boundary, allocation callbacks and ABI major one are outside this
amendment; the next sections authorise JP2 and JPH traversal, encoding and
cancellation.

## JP2 and JPH admission

This amendment authorises a separate container decoder handle over JP2 and JPH
files that are held in memory; a [later amendment](#files-read-on-demand) adds the
reading of a file on demand. Opening the handle reads the whole source once, in
one positioned read from offset zero, into a Rust-owned buffer, and calls the
facade's `inspect` on it. The handle then retains the bytes and the inspection
result, and no later call reads the source; the source, context and callback
obligations therefore end when creation returns. Before any read, a source longer
than a stated file-size ceiling fails with `RESOURCE_LIMIT`; the default ceiling
is 256 MiB and an options structure may set another. The buffer is reserved
fallibly, so a reservation failure is also `RESOURCE_LIMIT`. Only files that
inspection classifies as JP2 or JPH open; other input, raw codestreams included,
fails with `UNSUPPORTED` and refers callers to the general decoder. Damaged and
truncated files fail closed at creation with the facade's typed status. A file
whose rendering inspection refuses still opens, because its components may decode,
and the handle reports the refusal. A JPX file that lists `jp2 ` opens as the JP2
file that it is. The handle gives its first image, and only as components where
the file has several codestreams, and nothing says which rules of JPX it
[breaks](jpx.md#departures). The [JPX reader](#jpx-files) does, and a caller who
wants it asks for it.

The adapter calls only the facade's safe `inspect`, `decode_shape`, `decode`,
`decode_partial`, `decode_partial_info`, `decode_partial_component_info`,
`decode_component_info`, `decode_rendered_partial`, `decode_rendered_partial_info`,
`decode_rendered_description` and `decode_rendered_partial_description` operations
on the retained bytes. Container parsing, colour specification, palette,
component mapping, channel
definitions, opacity, premultiplied opacity, the Resolution box, component
mode, reconstruction and every refusal remain facade-owned. A container
request reuses the general request's checks and layout, with a mode byte in
place of its reserved byte. Component mode calls `decode_partial`; rendered
mode calls `decode` for the whole image and `decode_rendered_partial` for a
window or reduction, so the facade decides what it renders. The adapter itself
rejects only an unknown mode and a whole-image rendered request in the
codestream component domain, which the full rendered request cannot express.

`emuella_j2k_container_decoder_describe` continues to refuse rendered requests
with the facade's refusal when it has one, otherwise `UNSUPPORTED` with
`EMUELLA_J2K_FEATURE_COMPONENT_LAYOUT`. For rendered mode use
`emuella_j2k_container_decoder_describe_rendered`. It takes the decode request
and optional ICC options and checks the same limits for a whole or partial
rendering. Component mode gives `INVALID_ARGUMENT`. Both constructors support
the query without further source reads or sample reconstruction. The
positioned decoder calls the facade's `rendered_description` or
`rendered_partial_description`. Success describes the planned output.
Packet damage and invalid palette indices can still prevent decoding.

The caller owns the returned immutable inspection handle, independent of
the decoder, and destroys it once with `emuella_j2k_inspection_destroy`.
`emuella_j2k_inspection_color_model` reports its colour model separately,
preserving the layout of `EmuellaJ2kImageInfoV0`. Inspect each channel in
output order, including its own geometry, precision, sign and byte order.
Rendered channels have `EMUELLA_J2K_SOURCE_COMPONENT_NONE`. Both RGBA models
order red, green, blue, then opacity. `EMUELLA_J2K_COLOR_MODEL_RGBA_PREMULTIPLIED`
means the colour values already include the opacity factor.

Inspection results cross the boundary as plain data: the format, the
rendering support classification with its refused feature, the codestream
count and the stored capture and default display resolutions. A
whole-image rendered shape reports the facade's `decode_shape`.

Both constructors retain the facade's File Type box information. The additive
`emuella_j2k_container_decoder_file_type` reports the four brand bytes and
the compatible brand count in a separate output structure, preserving the
size of `EmuellaJ2kContainerInfoV0`. A single
`emuella_j2k_container_decoder_copy_compatible_brands` copies the entire list
through the existing bounded byte copy. It preserves file order, duplicates
and non-printable bytes. Neither query reads the source. A short destination
returns `INVALID_ARGUMENT` with all bytes unchanged. Use the stored bytes
for comparisons, since the facade's display strings substitute dots for
non-printable values. Brand compatibility never selects JPX operations.
In particular, `codestream_count` counts contiguous codestream boxes. It
cannot be used to select a second image or infer a layer count. Open
`emuella_j2k_jpx_file_create_positioned` explicitly for JPX codestreams,
layers, frames and departures. The existing inspection classifications
remain distinct. In memory a file with multiple codestreams can report
`SUPPORTED` for its first image even though positioned inspection checks
the entire presentation. On the two-image JPX fixture, both rendered
shape queries and both rendered decodes refuse `UNSUPPORTED` with
`EMUELLA_J2K_FEATURE_CONTAINER_BOX`.

Decoded images reuse the immutable image handle. A rendered channel's
descriptor reports a reserved source-component value that no codestream
component can have. A separate accessor reports the image's colour model.
Native regional and general outputs always carry a source index.
For an `UNSUPPORTED` facade refusal, the error handle retains the feature
translated by variant like the status. Other errors report no feature.
Rendering a malformed restricted ICC profile therefore reports
`UNSUPPORTED` with the colour-model feature.
The handle holds no mutable state, so concurrent calls on one handle are
permitted.

The trade-off is memory: a container decoder made this way holds the whole file,
bounded by the ceiling. The amendment adds no raw operation and no prohibited
construct; its exports delegate to the six existing raw-operation sites, and the
reviewed inventory grows only by those delegation entries. Encoding, direct
foreign output, asynchronous work, cancellation across the boundary, allocation
callbacks and ABI major one are outside this amendment.

## Encoding

This amendment authorises encoding of caller-owned planes with the facade's
general encoder, raw or in a JP2 or JPH file, and the wrapping of a codestream
that the caller already has. The adapter calls only the facade's safe
`general_encode_requirements`, `encode_general_with`, `encode_general_file` and
`wrap_codestream`. Coding, admission, limits, threads, every check of one
parameter against another and every box remain facade-owned; the
[general encoding](general-encode.md) and [file writing](file-writing.md)
records describe them. The adapter's own work is to turn plain data into the
facade's values. It refuses what no facade value can hold: an unknown number, a
non-zero reserved field, a count or span out of bounds, a value beyond the
facade's type, and a value beside the choice that would leave it unused.
Precinct sizes are the exception: a coding may give one for each resolution
level that any image can have, as the facade's own does, and those above its
levels are not used.

A colour given by the code points of Rec. ITU-T H.273 is four fields at the end
of the file description, and a description of the size that it had before them is
still accepted. The numbers go to the facade as they are, which refuses those that
are reserved.

An encode takes an image and, by pointers that may be null, options, markers, a
control and a file description. Each of these, and each component, coding, image
header, palette and writer, begins with `struct_size` and `abi_version`, so that
later parameters are fields appended to the structure that they belong to. Small
elements of arrays, such as a quantisation step, a volume, a comment, a channel
or a metadata box, have fixed layouts without a prefix. The components form an
array whose stride is the `struct_size` of its first element, which every
element must repeat, so an array of a later, larger structure is still read
correctly.

These descriptions need arrays of the caller's, as decode requests do not: the
planes, the elements above, comment text, a profile and metadata. Copying whole
planes only to avoid borrowing them would double the memory of an encode. The
amendment therefore adds one raw operation, a borrow of a foreign array as a
shared slice, with these rules:

- the element is a byte, a number or a structure of the C ABI, every bit pattern
  of which is a value, so reading it cannot make an invalid one; choices and
  booleans are integers until they are checked;
- a null or misaligned pointer, or a count whose bytes exceed the largest object
  or wrap the address space, is refused before the borrow, and a zero count
  borrows nothing and ignores its pointer;
- a count in a structure is held to a stated bound first;
- the borrow is of a value that lives in the export's own call, so the compiler
  refuses to let it leave the call. No handle keeps a caller's pointer; and
- the caller keeps the storage unwritten until the call returns. Worker threads
  of the facade only read it, and are done before it returns.

What the adapter copies from these arrays is a bounded number of elements times
a fixed size, however large the caller says that they are. The bounds are of
elements. Several elements may name one array: components may share a coding, its
steps and its precincts, tile progressions their volumes, and metadata boxes
their identifiers and data. Of these only the volumes would let a small
description name much, so they have a bound over all of them together; the
others are bounded by the bound of the array times that of the elements that name
it. The planes, text, profile and metadata are never copied by the adapter.

The facade's own memory is bounded by `max_working_bytes`, and the encoded bytes
by `max_output_bytes`. Their defaults are the facade's. A caller whose
parameters come from someone it does not trust must set both, because one does
not bound the other: a small image with many tiles or components needs working
memory that its output does not show.
The requirements operation reports what an encode will need, from a description
whose sample pointers and sizes it does not read.

A successful encode or wrap publishes one immutable Rust-owned handle that holds
all the bytes. The caller learns their size and either copies them whole into
storage of its own, or has them passed to a writer callback in order and in
bounded pieces. A copy into less capacity than the bytes need writes nothing.
The writer is the second raw operation that the amendment adds. It runs on the
calling thread only, after the encode is complete, with no lock held and nothing
of the library's borrowed but the handle's immutable bytes, and its first
non-zero status ends the call as `WRITER_IO`. Pieces already written stay
written, which only the consumer can undo; the handle is unaffected and may be
written again.

The trade-off is that a codestream is in memory whole before its first byte
is written, as it is in the facade, within the output limit. An encoder that
streams would need a facade operation of its own and is a later additive
decision. So are encoding from a positioned-read source and writing directly into
caller storage while encoding. Asynchronous work, allocation callbacks and ABI
major one remain outside this authority.

## Cancellation

This amendment authorises a caller to stop a decode or an encode that is
running. The facade already checks an atomic flag while it works. The boundary
needs a flag that both languages may use at once, and C++ and older C have no
layout in common with a Rust atomic. The flag is therefore the library's, behind
an opaque handle: `emuella_j2k_cancel_create` makes it unset,
`emuella_j2k_cancel_request` sets it, `emuella_j2k_cancel_reset` clears it, and
`emuella_j2k_cancel_destroy` releases it. A flag that the caller owned would need
a foreign atomic reference, which is another raw operation, for nothing more.

An operation that can be stopped is a companion of the one that cannot, with the
handle as one more parameter. The structures that exist do not change, so a
caller that does not cancel is unaffected. The rules are:

- one handle may be given to any number of operations, at once or in turn, and
  a request stops all of those that are running;
- a request may be made from any thread, from a source callback and from a writer
  callback. It only stores a flag, and neither waits nor allocates;
- a stopped operation returns `CANCELLED`, which no other cause reports, and
  publishes nothing, as any failure does. The decoder that it used may be used
  again;
- an operation given a handle that is already set stops before it codes or
  decodes anything. It may first refuse its request, so that a request that is
  not valid reports why;
- the request is seen at the next tile or code-block, not at once, and an
  operation that has passed its last check completes with `OK`. A source read
  that is waiting is not interrupted; its callback may return a failure instead;
- the handle outlives each call that it is given to. Reset is for a caller that
  knows that none of those is running, since one that has not yet seen the
  request may then miss it.

The amendment adds no raw operation: the exports borrow the handle and release
it as those of any other handle do.

## Files read on demand

This amendment authorises a container decoder that reads its JP2 or JPH file
through the positioned-read callback as requests need it, over the facade's
`SourceFileDecoder`. `emuella_j2k_container_decoder_create_positioned` reads the
headers of the file's top-level boxes, the contents of its signature, File Type
and JP2 Header boxes, and the marker segments of its codestream's headers. A
decode then reads the packets of the tiles that it needs. The size of the file
has no ceiling. In its place there are two on what is kept: the number of boxes,
with those in the JP2 Header box and the compatible brands of the File Type box,
and the bytes of their contents, and the header bytes, markers and tile-parts of
the codestream that the general decoder already limits.

The handle is of the type that exists, so every operation on a container decoder
serves both. Its obligations differ: the source, its context and its callback
must stay valid and unchanged for as long as the handle exists, as those of a
general decoder must, and concurrent use of the handle may call the callback
concurrently.

It fails closed as the decoder in memory does, and for the same reasons, because
the facade judges the boxes with the same parser. The codestream is not read
whole when the handle is created, which has two effects. Damage in the packets
of an HTJ2K codestream is found by the request that reads them. And a file whose
codestream the general path does not admit is refused at creation, where the
decoder in memory opens it and refuses the request. The facade's
[presentation record](jp2-presentation.md) states both.

The amendment adds no raw operation. The source callback is invoked in the one
place that it already is.

## ICC options

This amendment authorises a rendered request through any ICC profile that the
facade evaluates, with the caller's rendering intent and black point
compensation. They are options of a request and are not part of the structure of
one, which has no room for them, so they are in a structure of their own,
which the companion operations take and which may be null. The facade owns the
evaluation and each refusal. The adapter refuses an unknown intent, black point
compensation without an intent, and an intent beside a request in component mode,
which would not use it.

## Metadata

This amendment authorises reading a file's XML, UUID, UUID Info and Intellectual
Property boxes through the facade's `read_source_file_metadata`.
`emuella_j2k_file_metadata_read` returns an immutable handle that owns the
contents of the boxes, within the same two limits on boxes and bytes.
`max_boxes` counts every box at the top level of the file and directly in its JP2
Header box, returned or not, and the compatible brands in its File Type box.
Because the handle copies what the facade read before that is released, the call
can briefly hold about twice `max_bytes`. The handle keeps neither the source nor
its context. The kinds are the numbers that the encoder
takes, so that boxes that were read can be written, and each box says whether it
was at the top level or in the JP2 Header box. The contents cross the boundary
by the existing bounded copy, whole or not at all. They are the file's bytes and
are not to be trusted: the library does not parse XML, resolve an address or
follow a link.

## ICC profiles of files

This amendment authorises reading the ICC profiles of a JP2 or JPH file's Colour
Specification boxes through the facade's `read_source_file_icc_profiles`.
`emuella_j2k_file_icc_profiles_read` returns an immutable handle that owns their
bytes. Its source, its two limits, what `max_boxes` counts, the memory that the
call briefly holds and the bounded copy are those of [metadata](#metadata), and
`max_bytes` counts the bytes of the signature, File Type and JP2 Header boxes. Each
profile says which Colour Specification box has it and by which of the methods that
the encoder takes. The bytes are the file's and are not to be trusted: this call
does not parse them.

## Cinema profiles and regions of interest

This amendment authorises the encoder's digital cinema profiles and its regions
of interest. As the encoding amendment provides, they are fields at the end of
the structures that they belong to: the profile and its frame rate in the
options, and the region in the component. An encoder structure of the size that
it had before is still accepted, and has neither. The adapter reads as many
bytes as `struct_size` states, never more, and refuses a size between two
versions, which no header has declared. In an array of components the stride
remains the size of the first.

A mask is one more array of the caller's, borrowed for the call by the rules
above, with its stride and length checked by the facade. The facade owns the
admission of both and what they do; [cinema profiles](general-encode.md) and
regions are described there.

## Part 2 encoding

This amendment authorises the extensions of ISO/IEC 15444-2 that the facade's
encoder uses, which [Part 2 encoding](part2-encoding.md) describes. They are one
field at the end of the markers, `part2`, that names an
`EmuellaJ2kEncodePart2V0`. Markers of the size that they had before are still
accepted and have none, and an encode without them gives the bytes that it gave.
Every function that takes markers takes the extensions with them. The facade
admits them for a raw codestream alone, and refuses them for a JP2, JPH or Motion
JPEG 2000 file and for a cinema profile.

The adapter calls the facade's `general_encode_component_depths`,
`general_encode_decorrelation` and `GeneralEncodeDecomposition::sub_band_gains`
besides, for the three functions that help to describe an encode:
`emuella_j2k_encode_component_depths`, `emuella_j2k_encode_decorrelation` and
`emuella_j2k_encode_sub_band_gains`. `emuella_j2k_encode_step_derived_for_size` calls
`GeneralEncodeStep::derived_for_size` for any encode, takes three numbers and writes
one step, which is zero after a failure. What an extension means, which go together
and every refusal are the facade's. A refusal has the facade's name for the
parameter and its words.

The arrays are borrowed for the call by the rules of [encoding](#encoding), with
the same operation in the same place. These are the adapter's own:

- **Numbers with a type.** An `EmuellaJ2kEncodeNumbersV0` names an array and the
  type of its elements, which is also the type that the codestream holds. The
  borrow is of that type, so the array must be aligned for it. Numbers are lent to
  the facade as they are, and it refuses those that are not finite. A type that
  the place does not admit is `INVALID_ARGUMENT`.
- **Bounds on every list,** checked before it is read. They are at or above what
  the facade admits. Several stages may name one array of collections, so
  `EMUELLA_J2K_ENCODE_MAX_COLLECTIONS` is over all stages together. An array's
  numbers are lent and not copied, and the facade bounds how many it reads.
- **Values beside a choice that leaves them unused,** such as a table without the
  point transform that has one or a scale for a reversible kernel, are
  `INVALID_ARGUMENT`.
- **Outputs of known length.** Sub-band gains and depths come with their count,
  which a caller may ask for first, and are written whole or not at all. The
  numbers of a decorrelation are as many as the components that the caller names
  and keeps, and the caller states the room for the array, so its size is checked
  before the work.

`working_bytes` of the requirements leaves out the marker segments that hold
component stages and the arrays that they are made from, as it leaves out coded
bytes. The encoder holds these beside it and counts them towards
`max_working_bytes`, so a limit must have room for both.

A decorrelation reads the samples of the image and can be cancelled, as an encode
can. The amendment adds no raw operation and no prohibited construct. Its exports
hold no state, so concurrent calls may share a description.

## JPX files

This amendment authorises reading [JPX files](jpx.md) with two nominal handles,
under the names of the [adapter page](adapters.md#reading-jpx-files). The adapter
calls only the facade's `read_jpx` and the accessors of what it returns,
`read_jpx_codestream`, `decode_jpx_layer`, `compose_jpx_thread`,
`JpxFrames::pause` and `JpxPausedFrames::resume`. Every rule, default, limit and
refusal is the facade's.

`emuella_j2k_jpx_file_create_positioned` reads the whole source once, into
storage that is reserved fallibly, after a file above the file-size ceiling is
refused with `RESOURCE_LIMIT`. The source, its context and its callback are not
used after that. Two more limits, on boxes and on the joined bytes of boxes, are
those of `JpxLimits`. A file that breaks a rule of JPX opens, and the
description that opening it fills in has the number of rules that it breaks. No
option turns that off.

What `read_jpx` returns borrows the file, and a handle cannot borrow from itself
without an unsafe operation. The file handle therefore keeps the bytes and the
limits, behind an `Arc`, and reads the boxes again for each call. That is
bounded by the limits and by the length of the file, does not read a codestream
that the call does not ask for, and needs no lock: the handle is immutable, and
any number of calls may use it at once.

A description is a structure of fixed size, and what varies in length is a list
beside it. A structure has the counts of its lists. A list function takes the
first entry and the number of entries, and writes all of them or none. It makes no
entry that it is not asked for, since a small file can say that it has billions of
layers. Each entry is a value of the ABI, written by the existing checked write at
an address that wrapping arithmetic makes from a pointer the caller vouches for,
so the adapter forms no foreign slice. Bytes cross by the existing bounded copy,
whole or not at all. A number or a range that a file does not have is
`INVALID_ARGUMENT`. Contents, labels and addresses are the file's, and are not to
be trusted: the library parses no XML, resolves no address and follows no link. It
does not read the parts of a codestream that are in another file, and refuses
them.

Decoding a layer gives the existing image, and reading a codestream the existing
encoded bytes. Either is independent of the file handle.

A frames handle is one presentation of the file. It shares the bytes, so that the
file handle may be destroyed first, and holds a `JpxPausedFrames` in a mutex.
`emuella_j2k_jpx_frames_next` takes the lock for the whole call, resumes, draws
one picture and pauses again. Concurrent calls on one handle therefore wait for
one another and each gets a picture of its own, in an order that they do not
choose; calls on different handles do not wait. The end is a success with a null
image. A refusal while pictures are drawn is reported once, and none follows it.
A contained panic ends the pictures of its handle, and the other handles are not
affected, because the paused state is taken out before it is resumed and put back
only after success. The state holds one picture and the layers that a later one
uses again, within the limits of `JpxFrameLimits`.

No JPX operation of the facade can be cancelled or gives part of a layer, so no
function takes a cancellation handle, a region or a reduction.

## Writing JPX files

This amendment authorises writing [JPX files](jpx.md#writing-a-file) with one
function, `emuella_j2k_jpx_write`, over the facade's `write_jpx`. What a file is to
have is an `EmuellaJ2kJpxContentsV0`, which names a list for each list of the
facade's `JpxContents`. Every default and rule is the facade's: it completes the
description, checks it against the codestreams and reads the finished file back.

The function borrows the caller's arrays by the rules of
[encoding](#encoding), with the same operation in the same place, and adds none.
The headers of codestreams and layers, and extensions and instructions, are arrays
whose stride is the `struct_size` of the first. A colour, an instruction set and a
metadata box need lists beside the structure that reading fills in, so an element
of theirs has a fixed layout, and points to that structure and to the lists. A
caller can therefore give back what it was given. Bytes, which are those of
codestreams, profiles, palettes and boxes, are borrowed for the call and not
copied by the adapter.

These are the adapter's own:

- **One bound for all lists.** An entry counts each time that something names the
  list it is in, and a description has at most
  `EMUELLA_J2K_JPX_WRITE_MAX_ENTRIES` of them. The count is taken before a list is
  read, so a short description that names a long list many times is refused, not
  copied. The bytes that lists name have no such bound: the file is as long as all
  of them, each time that they are named, and that is the caller's to limit.
- **Groups of codestreams** are a list in which an entry names the one that it is
  in, which comes before it. There is thus no circle and no recursion over foreign
  pointers. Groups are at most 32 deep.
- **Values that a file cannot have**, such as `EMUELLA_J2K_JPX_OTHER`, an unknown
  number, and a value beside a choice that leaves it unused are
  `INVALID_ARGUMENT`.

A success publishes the existing encoded bytes, which are whole and independent of
the description. Until then the output is null, and nothing of a file that is
refused can be had. The call holds no state, so concurrent calls may share a
description. A panic is contained. The facade cannot stop this operation, so
there is no cancellation.

## Motion JPEG 2000 files

This amendment authorises reading [Motion JPEG 2000 files](motion-jpeg-2000.md)
with one nominal handle, under the names of the
[adapter page](adapters.md#motion-jpeg-2000). The adapter calls only the facade's
`Mj2Movie::read` and the accessors and decodes of what it returns. Every rule,
limit and refusal is the facade's.

`emuella_j2k_mj2_movie_create_positioned` reads the whole source with one call,
once its length is known to be within the file-size ceiling, into storage that is
reserved fallibly. The source, its context and its callback are not used after
that. The handle keeps the bytes, and reads the boxes of the movie again for each
call, for the reason that a [JPX file](#jpx-files) does. It needs no lock either:
the handle is immutable, and any number of calls may use it at once.

A track is named by its number in the file, and everything else by its place in a
list. The structures and the lists beside them follow the rules of JPX files: a
range that a list does not have is `INVALID_ARGUMENT` and writes nothing, and a
list may be asked for in parts, since a small file can say that it has a great
many samples. The data of samples cross by the existing bounded copy, as they are
in the file, whole or not at all. That is how audio is read: no function decodes
it.

A decode takes the request of a [JP2 file](#jp2-and-jph-admission) and gives the
existing image, which is independent of the handle. The facade cannot stop it, so
it takes no cancellation handle.

## Writing Motion JPEG 2000 files

This amendment authorises writing [Motion JPEG 2000
files](motion-jpeg-2000.md#writing) with a second handle, over the facade's
`Mj2Writer`. It holds the description of the tracks and the place, length and
duration of each sample, never a frame.

Each function that appends to the file takes an `EmuellaJ2kWriterV0` for that call
alone, and passes it what the facade appended, by the rules of [writer
callbacks](#writer-callbacks). The facade never goes back in the file, so offsets
only rise, from call to call as in one call. The inputs are borrowed for the call
by the rules of [encoding](#encoding), with the same operation in the same place.

- **A refusal changes nothing.** The facade leaves its writer as it was where a
  call fails, and the adapter passes nothing on until the call has succeeded. This
  holds of a frame that does not encode and of one that is cancelled. The caller
  may go on.
- **A callback that fails ends the file.** Nobody knows then what the caller's
  file has, so the handle permits only destruction, and so it does after a panic.
  Every later call says so with `INVALID_ARGUMENT`.
- **One call at a time.** A lock is held only to take the file out of its handle
  and to put it back, not while the call encodes or the callback runs. A call that
  finds the file taken is refused with `INVALID_ARGUMENT` and does not wait, since
  the caller of that call may be the callback of the other. Between calls the
  handle may move between threads.
- **Nothing is written by destruction.** A file is whole when
  `emuella_j2k_mj2_writer_finish` has succeeded, and only then. What the callback
  took before that is the caller's to discard.

## Boundary and dependency direction

The safe Rust facade remains the semantic owner:

```text
C or C++ consumer
        |
        v
emuella-j2k-capi     C layout, ownership and failure translation only
        |
        v
emuella-j2k          safe public Rust facade
        |
        v
core/codestream/container/transform/entropy crates
```

The C API must not expose Rust layout, generics, trait objects, references,
slices, `String`, `Vec`, panics or allocator obligations. The codec crates must
not depend on the C API crate or GDAL. A GDAL adapter owns `VSILFILE` and GDAL
object semantics; the C API sees only the positioned source contract.

Source inspection is an additive safe Rust facade operation, not C ABI code. It
is implemented and verified in `emuella-j2k`; the C discovery operation
delegates to it so both operations share the same codec-owned interpretation of
image properties. The C API may not read markers or reconstruct private parser
behaviour in a later extension.

## Rust calling contract

The crate also produces an `rlib`. Every pointer-dependent export is therefore
an `unsafe extern "C" fn`, with an individual `# Safety` section stating the
caller obligations. Only the pointer-free ABI and package version queries
remain safe. Rust consumers must acknowledge storage validity, handle lifetime
and ownership, output non-aliasing, callback lifetime and concurrent-use rules
at each call. This corrects the Rust API's safety contract without changing C
symbol names, calling convention or structure layouts.

Null, alignment, capacity and structure-size checks detect some invalid
arguments; they cannot establish allocation provenance or prevent use after
destruction. The private pointer helpers and panic boundary are also unsafe,
so a safe helper cannot hide these obligations. `unsafe_op_in_unsafe_fn` is
denied and each unsafe call has an explicit justification.

## C representation

Only fixed-width integers, `size_t`, raw pointers, function pointers and
`#[repr(C)]` plain-data structures may cross the boundary. In particular:

- status, mode and option values use fixed-width integer typedefs and named
  constants, not a Rust enum;
- every incoming integer is validated before conversion to a Rust enum or
  bounded type;
- C booleans are fixed-width integers with only zero and one accepted;
- offsets and source lengths are unsigned 64-bit values;
- byte spans always carry an explicit capacity or length;
- arithmetic converting offsets, dimensions, strides and capacities is checked;
  and
- structures never contain a Rust-owned field, an opaque handle or a pointer
  whose target layout is not itself part of the C contract.

Extensible input structures begin with `struct_size` and `abi_version` fields.
The implementation checks the minimum size before reading a field, ignores
known-compatible trailing storage, and rejects an incompatible ABI major.
Reserved fields must be zero and are not an invitation for consumers to store
private state.

Opaque handle declarations give C nominal type separation between decoder,
workspace, image and error values. Their pointees remain private Rust types.

## Ownership and lifetimes

The allocator that creates storage must release it. C and C++ code must never
`free` or `delete` a Rust allocation, and Rust must never release consumer-owned
storage or a callback context.

The initial handle rules are:

| Value | Owner | Lifetime and release |
|---|---|---|
| Source context | Consumer | Must remain valid and immutable in identity until every decoder using it is destroyed and all calls have returned; a container decoder made in memory, a metadata handle, a JPX file and a Motion JPEG 2000 file use it only while they are created; Rust never releases it |
| Decoder | Rust library | Created through the ABI and destroyed exactly once after its operations have quiesced |
| Workspace | Rust library | Created through the ABI; exclusively borrowed by one active call and destroyed exactly once when idle |
| Image | Rust library | Immutable after publication; destroyed exactly once after all borrowed observations and copies finish |
| Error | Rust library | Immutable after publication; destroyed exactly once after diagnostic copies finish |
| Encoded bytes | Rust library | Immutable after publication; destroyed exactly once after all copies and writes finish |
| File metadata | Rust library | Immutable after publication; destroyed exactly once after all copies finish |
| JPX file | Rust library | Immutable after publication; destroyed exactly once after all calls on it have returned, before or after the frames, images and bytes that came from it |
| JPX frames | Rust library | Created through the ABI; every call on it takes its lock; destroyed exactly once after all calls on it have returned |
| Motion JPEG 2000 file that was opened | Rust library | Immutable after publication; destroyed exactly once after all calls on it have returned, before or after the images that came from it |
| Motion JPEG 2000 file that is being written | Rust library | Created through the ABI; used by one call at a time; destroyed exactly once after that call has returned, whether the file is finished or not |
| Cancellation flag | Rust library | Created through the ABI; may be set, cleared and read from any thread, and destroyed exactly once after every call that it was given to has returned |
| Destination buffer | Consumer | Valid and exclusively writable for the complete synchronous copy call |
| Encoder input | Consumer | Every structure, plane and array that an encode, wrap, JPX write or Motion JPEG 2000 write call names stays valid and unwritten until that call returns; Rust keeps no pointer to it |
| Writer context | Consumer | Used only by the callback, during the call that names it; Rust never releases it |

A null handle passed to a destroy operation is a no-op. Reusing a non-null
handle after destruction, destroying a copied handle twice, or destroying a
handle during an active call violates the C contract. The implementation must
not publish a partially initialised output handle on failure.

The first decode API returns Rust-owned image storage. Accessors may lend a
read-only pointer only for a documented synchronous lifetime tied to that image
handle; the baseline GDAL adapter should use an explicit bounded copy. Direct
decode into foreign storage is deferred until profiling justifies its larger
aliasing and failure-atomicity contract.

## Positioned-read callbacks

The source callback family mirrors `CodestreamSource`: report a stable length
and fill an exact range at a logical unsigned 64-bit offset. The implementation
passes Rust-owned writable storage to the read callback, and does not call it for
a range without bytes. A callback must either fill the complete requested range
or return a failure; a short successful read is not representable.

For the decoder's complete lifetime, the consumer guarantees that:

- the context pointer remains valid;
- source length and bytes do not change;
- callbacks use the platform C calling convention and return normally;
- callbacks do not retain the temporary destination pointer;
- callbacks do not re-enter Emuella using a related handle, except to request
  cancellation;
- callbacks do not destroy or mutate an Emuella handle; and
- callbacks are safe for concurrent invocation.

The C++ consumer must catch all exceptions within its callback and translate
them to the callback's I/O status. No C++ exception may enter Rust. Callback
failure is reported as an I/O error with logical range provenance where
available; the ABI does not depend on ambient `errno`.

The additive `emuella_j2k_decoder_create_indexed` constructor takes explicit
positive byte/count ceilings and lazily retains one successful codec-owned
[Part 1 source index](part1-source-index.md) across inspection and different
regional requests. It fails over-budget requests without fallback; the original
`emuella_j2k_decoder_create` retains its prior one-shot source admission. Only
index construction is serialised; published metadata is
immutable and independent workspaces can decode concurrently. Failed construction
publishes no state and can retry transient source failures. Index budgets bound
retained headers and metadata; compressed bodies stay with the callback source.

The first implementation may serialise a cursor-based source internally or in
the consumer adapter, but that serialisation must not weaken the public
concurrent-callback contract. Asynchronous callbacks, callback unregistration
and callback-owned context release are outside the initial ABI. A callback that
must give up a read returns a failure; [cancellation](#cancellation) does not
interrupt it.

## Writer callbacks

`emuella_j2k_encoded_write` passes encoded bytes to a consumer's callback, on
the calling thread and one piece after another, and so do the functions that
[write a Motion JPEG 2000 file](#writing-motion-jpeg-2000-files). Each piece has
the offset of its first byte, starting at zero and without gaps, and at least one
and at most `max_piece_bytes` bytes. For a Motion JPEG 2000 file the offsets go on
from one call to the next. The callback must take the whole piece or return a
non-zero status; a short write is not representable.

During the call the consumer guarantees that:

- the context pointer remains valid;
- the callback uses the platform C calling convention and returns normally;
- it does not write to the piece, read beyond its length or keep its pointer;
  and
- it does not destroy the handle that is being written.

It may otherwise use the library, the handle that is being written included,
because no lock is held and the handle does not change. Of a Motion JPEG 2000 file
that is being written the handle does change, so a call with it is refused until
the call that the callback serves has returned. The rules for C++
exceptions are those of source callbacks. A failure is reported as `WRITER_IO`
with the callback's status and the offset of the refused piece in the
diagnostic.

## Threading contract

The initial ABI has synchronous calls only. Thread safety is defined per
handle, not inferred from C pointer constness:

- an initialised decoder is immutable and may serve concurrent operations;
- every concurrent decode uses a distinct workspace and distinct output;
- a workspace has at most one active operation, though it may move between
  threads while idle;
- an image, encoded bytes and an error are immutable and may be observed
  concurrently;
- an encode or a JPX write holds no state between calls, so concurrent ones may
  share their input, which each only reads; worker threads end their use of that
  input before the call returns;
- a JPX file is immutable and may serve concurrent calls;
- calls on one JPX frames handle run one after another, whichever threads make
  them;
- a Motion JPEG 2000 file that was opened is immutable and may serve concurrent
  calls, and one that is being written serves one call at a time, refuses another
  meanwhile and may move between threads;
- a writer callback runs on the calling thread;
- a cancellation flag is atomic, and any thread may request, reset or observe it
  during any call;
- creating or destroying a handle is not concurrent with another operation on
  that handle; and
- source callbacks may run concurrently, including from internal codec workers.

The implementation must enforce these claims with compile-time `Send`/`Sync`
assertions for the private state and mixed-language concurrency tests. It must
not add an `unsafe impl Send` or `unsafe impl Sync` to obtain a desired result.
If the private types do not naturally satisfy the contract, the implementation
must add safe synchronisation or revise this record before publishing the ABI.

## Errors and diagnostics

Every fallible operation returns a fixed-width status code. The initial stable
categories are conceptually:

- success;
- invalid argument or ABI structure;
- invalid or truncated input;
- unsupported input or request;
- source I/O failure;
- writer callback failure;
- allocation or resource-limit failure;
- cancellation by the caller;
- internal invariant failure; and
- contained Rust panic.

Exact numeric values and names are fixed by the generated version-one header,
not by this design-only record. Unknown status values must remain representable
by consumers. Expected invalid, unsupported, I/O and resource outcomes are
ordinary errors and must never be implemented with panic.

The status follows the kind of error that the facade gives, and the adapter does
not judge a message. The facade reports a size that overflows its arithmetic as
invalid input: a stride, a step or dimensions whose products do not fit describe
no image. A caller sees `INVALID_INPUT` for these, with the cause in the
diagnostic, whether they come from a file or from its own arguments.
`RESOURCE_LIMIT` is for a stated limit, and for storage that the facade or the
adapter could not have. `emuella_j2k_error_allocation_failed` tells those two
apart: it copies one from a diagnostic about storage, and zero from every other.
[Storage that cannot be had](error-handling.md#storage-that-cannot-be-had) says
which allocations are checked. `INVALID_ARGUMENT` is for what the adapter
refuses before the facade is called, and for a parameter that the facade names.

Detailed diagnostics use an optional immutable Rust-owned error handle returned
for the failed call. Error messages are UTF-8, informational and not a stable
matching interface. Consumers obtain the required byte count and copy the
message into their own explicitly sized buffer. There is no process-global or
thread-local last-error slot, so nested and concurrent calls cannot overwrite
one another's diagnostics.

On success, output handles and scalar outputs are fully initialised and the
error output is null. On failure, ordinary outputs retain their documented
input value or are set to a defined null/zero state before return. Plane-copy
failure does not publish a partial logical result; the implementation validates
all dimensions, products, strides and capacity before the first write.

## Panic and exception containment

No unwind may cross the ABI in either direction. Exports use the non-unwinding
`extern "C"` ABI. Every export capable of reaching codec or allocation logic
contains an outer `catch_unwind` barrier and translates an unwinding Rust panic
to the panic status. The C API library is built with an unwinding panic strategy
so that barrier can operate; `panic=abort` is not an acceptable release profile
for an in-process GDAL dependency.

`catch_unwind` is containment for a library defect, not normal error handling
or proof that state remains usable. A panic must not publish a new handle or
image. Any mutable handle involved in the call is poisoned and permits only
destruction. Destruction and diagnostic fallback paths must be non-panicking.
Tests deliberately exercise the containment path without relying on a panic
for ordinary validation.

The callback contract prohibits foreign exceptions. The C++ GDAL adapter must
mark callback shims non-throwing, catch every exception internally and return an
I/O or internal-error status. The project will not use `C-unwind`.

## ABI versioning and packaging

The first implementation will become ABI major version 1 only when its header,
library and tests are accepted together. Before that point, generated artefacts
are experimental and carry no binary compatibility promise.

Once published:

- every exported symbol uses the `emuella_j2k_` prefix;
- the library exposes its ABI major and package version;
- the shared-library soname carries the ABI major on platforms that support it;
- compatible releases do not remove or change an existing symbol or reinterpret
  an existing field;
- new functions and named constants may be added compatibly;
- structures grow only by appending fields guarded by `struct_size`;
- a breaking ownership, layout, calling, threading or semantic change requires
  a new ABI major; and
- static and shared builds implement the same public contract.

The generated C header is a release artefact and the source of truth for native
consumers. CI regenerates it with a pinned `cbindgen`, fails on drift, compiles
it as both C and C++, and compares exported symbols with an allow-list. A C++
RAII convenience wrapper may be provided as header-only source, but it is not a
separate binary ABI.

## Initial unsafe budget

All existing codec, parser, container, transform, entropy, facade and CLI crates
retain `unsafe_code = "deny"`, but for the `signals` module of the CLI. It has
the C library note a signal to stop, no library links it, and it is outside this
budget, its inventory and its audit. Among library crates, two contain
project-authored unsafe code; the only other occurrences are in the test-only
allocation-meter examples of `emuella-j2k-test-support` and the fuzz targets that
call the C interface, which are never linked into codec libraries.
`emuella-j2k-capi` holds the C boundary that this budget governs. The internal
`emuella-j2k-accel` crate predates this record and holds acceleration kernels
behind checked safe wrappers; the [architecture](architecture.md) describes it.
That crate is outside this budget, its inventory and its audit. Generated code
and dependency unsafe code are reported separately and never represented as
eliminating risk.

The initial C API permits only these unsafe categories:

1. one explicit unsafe export-name attribute for each allow-listed
   `emuella_j2k_` symbol;
2. conversion between an opaque handle pointer and its private Rust allocation,
   including the exactly-once destruction path;
3. checked reads from C plain-data input pointers and checked writes to scalar
   or handle output pointers;
4. a checked copy between Rust storage and a caller-provided byte range;
5. invocation of a validated foreign positioned-read or writer callback; and
6. a checked borrow of a foreign array of plain data for the synchronous call.

Categories 2 through 6 have eight raw-operation sites. Six date from decoding:
read callback invocation, plain-data read, output write, opaque-handle borrow,
allocation reconstruction and byte copy. [Encoding](#encoding) adds writer
callback invocation and the borrow of a foreign array. `scripts/check-c-api.sh`
checks a reviewed inventory of every production unsafe block, including helper
delegation, by source file through `scripts/audit-c-api-unsafe.py`, which fails
on a source file that the inventory does not name. The gate also refuses
`from_raw_parts` anywhere but in its one place in the encoding source. Changes to
an operation or delegation expression require updating that inventory after
review. Its deliberately narrow source recognition rejects unfamiliar block
shapes; it complements the compiler lint and independent safety review rather
than claiming to parse arbitrary Rust. It reads the whole of a file, so that
production code after a test module, or in a file named for tests, is refused.
Regression probes reject added operations before and after the decode test hook,
within a delegation block, and inside nested blocks. Each raw operation must
remain local, carry a `// SAFETY:` comment explaining its validity, alignment,
aliasing, length, lifetime and concurrency preconditions, and immediately return
to safe types.

Explicit unsafe calls to these helpers, the panic boundary and the public
exports forward the documented caller obligations and need their own local
safety justification. These calls are not additional raw operations. This
replaces the original eight-block ceiling: counting delegation blocks would
penalise enforcing the Rust calling contract and encourage safe helpers that
conceal unchecked preconditions. Adding a raw operation or a prohibited
construct still requires an amended design record and independent safety
review; neither larger blocks nor macros may conceal such a change.

The implementation prohibits:

- `unsafe trait` or `unsafe impl`, including manual `Send`/`Sync`;
- `static mut`, mutable foreign globals or unsynchronised global handle state;
- `transmute`, unions, unchecked indexing or uninitialised typed values;
- borrowing a foreign buffer beyond the synchronous call;
- reconstructing a Rust `Vec`, `String` or `CString` from foreign ownership;
- cross-language unwinding or `C-unwind`;
- callbacks that return borrowed foreign storage; and
- allocator interposition or consumer release of Rust storage.

An implementation that needs another raw operation or a prohibited operation
must stop and amend this design record with the motivating evidence and a new
independent safety review. Unsafe reduction is not allowed to weaken checks,
failure atomicity, source stability or resource bounds.

## Verification gates for the first implementation

The current gates on Linux and Windows x86-64 check header drift, the
shared-library symbol allow-list, layout assertions, and C11/C++17 compile,
shared/static link and runtime source-inspect-decode-copy journeys. Rust tests
cover ordinary pointer validation, callback failure and provenance, malformed
input, bounds, workspace reuse, natural `Send`/`Sync`, panic containment and
poisoning.
The additive multi-component request, indexed copy/descriptor and work accessor
retain these six raw-operation sites and extend the helper-delegation inventory.
Native C11/C++17 shared and static tests also check their full layouts, reordered
MCT samples, bounds, padding, reuse and dependency work counts. For the general
decoder, Rust and native tests compare descriptors and padded plane copies with
the in-memory facade on project-authored general Part 1 and HTJ2K codestreams.
Both native languages compare all ten counters with the positioned facade
on the same requests. Tests cover request validation before source reads,
fail-closed creation on damaged input, output-sample limits and panic
containment. Rust, C11 and C++17 tests run concurrent requests on one
general decoder. Both native consumers require overlapping source callbacks,
check two different crops and request work counters for one of them. Their
build fails if `NDEBUG` disables assertions.

For the container decoder, Rust and
native tests compare rendered and component-mode descriptors, colour models and
padded plane copies, or the refusal status and feature, with the in-memory
facade on project-authored JP2 and JPH files covering greyscale with a
Resolution box, RGB, palette with component mapping, reordered channel
definitions with opacity and premultiplied opacity, HTJ2K and code points in
JPH, a malformed restricted ICC profile and off-grid sYCC crops at full and
reduced resolution. Both crops must decode with the facade's exact samples.
The tests also cover the single whole-file read, the file-size ceiling,
request validation, fail-closed creation on damaged and truncated files and
raw codestreams, panic containment and concurrent requests on one container
decoder. Both native consumers start two callers together for the sYCC crops
on each of the in-memory and positioned decoders. The starting barrier makes
no assumption about which thread the scheduler will run first.

For encoding, Rust tests give every parameter that the C ABI has to it and to
the facade and require equal bytes, or the same refusal, for raw codestreams,
files and wrapped codestreams. They cover malformed prefixes, reserved fields,
counts, spans, alignment and choices of every structure, larger structures of
later versions, the bound over shared volumes, limits, thread counts, every
truncation of a codestream to wrap, whole-or-nothing copies, pieces and failures
of a writer, concurrent copies of one handle and panic containment. Native
C11/C++17 shared and static tests assert every layout, encode mirrored
project-authored images, and compare the bytes, copied and written, with those
that the facade gave the fixture generator.
For cancellation, Rust tests stop decodes and encodes before they start, from a
source callback and from another thread, and use the same decoder afterwards. For
files read on demand they compare every result, or refusal, with the decoder in
memory, and check that a request reads only the bytes that it needs, that each
truncation and each damaged box fails closed, and that the limits hold. They
compare the ICC options, metadata, cinema profiles and regions with the facade,
and read encoder structures of each earlier size. Native tests assert the new
layouts and run each operation.
For the extensions of Part 2, one project-authored list has an encode of each
alone, encodes of several together and every refusal of the facade. Rust tests
describe each through the ABI and require the facade's bytes, or its refusal with
the same words, the same requirements, and the image back from a decoder. They
also cover the depths, gains and decorrelation, malformed structures, unknown and
unused values, null and misaligned lists, the bound over shared collections,
larger structures of later versions, files that refuse the extensions, and JPX
files that hold them. Native C11/C++17 tests assert the layouts, describe an
encode of most of the extensions and require the facade's bytes.
For JPX files, one text says what the facade gives for a file: every description,
list, copied byte, codestream, layer, picture and refusal, with its message. Rust
tests and the native C11/C++17 tests each write that text from ABI calls alone,
for project-authored files that have every kind of description and break each rule
that a file may break, and require the same text. Rust tests require it of
truncated and altered files too. They also cover each list with ranges that it
has and has not, copies that do not fit, the limits against the facade's, the
options, the single read of the source, pictures after the file is destroyed,
presentations taken by turns, concurrent calls on both handles and panic
containment.
For writing JPX files, Rust and native C11/C++17 tests describe the
project-authored files again, by hand and from what reading them gives, and
require the facade's bytes. Rust tests also require the facade's own refusals,
and cover values that mean nothing, null and misaligned lists, larger structures
of later versions, the bound over all lists, the depth of groups, concurrent
calls on one description, and bytes that outlive it.
For Motion JPEG 2000 files, one text again says what the facade gives for a file:
every description, edit, sample, byte of data, sample at a time, picture and
refusal. Rust and native C11/C++17 tests write it from ABI calls alone for
project-authored files. Rust tests also require it of damaged files, and cover
ranges, copies that do not fit, limits, the single read of the source, concurrent
calls and panic containment. For writing them, those tests describe the same films
through the ABI and require the facade's bytes, whatever the size of a piece. Rust
tests also cover every choice of fields and graphics mode, refusals and
cancellation that leave the file as it was, a callback that fails at each piece or
calls the library again, a panic, a busy handle, and a handle that moves between
threads.
Compile-fail Rust consumer tests independently require unsafe calls for each
pointer-dependent export, with safe version queries as positive controls. The
reversible-MCT regional regression also checks exact one-plane output through
the existing request, image-descriptor and copy calls.

### Pointer, handle and callback checks

Run `sh scripts/check-c-api-miri.sh` with the `miri` and `rust-src` components
of nightly Rust. Set `EMUELLA_MIRI_TOOLCHAIN` to select another nightly.
The script runs named unit tests against the production helpers. A missing
or ignored test fails the check.

- Strict provenance covers descriptor reads, scalar and handle writes,
  borrowing and destroying handles, diagnostic copies, foreign array borrows
  and writer callbacks. The tests pass null, misaligned and oversized
  arguments that the helpers reject before accessing storage.
- The source tests exercise positioned reads, including callback failure,
  workspace reuse, rejected requests, untouched counters and images that
  outlive general and JP2 decoders. They use Miri's default checks. The source
  adapter stores the callback context as an exposed address and reconstructs
  it with `with_exposed_provenance_mut`. Miri warns that this can hide pointer
  errors. These tests cannot establish the provenance of a caller's context.

Miri runs Rust callbacks using the C calling convention. The native consumers
exercise the compiled library and the actual language boundary.
`sh scripts/check-c-api-sanitised.sh address` instruments Rust and the native
consumers with AddressSanitizer and adds UndefinedBehaviorSanitizer for C and
C++. Use `thread` for ThreadSanitizer. See [testing](testing.md) for the
toolchains and leak checks. The `c_api_read` and `c_api_write` fuzz targets
exercise operation sequences. The reader includes work publication on
success and preservation on failure, compatible-brand copy bounds and
rendered channel discovery against decoded images.

### Remaining requirements for major one

These checks leave the ABI at experimental major zero. Review the complete
list on every proposed platform, including toolchain coverage and the
platform-specific shared-library version and export controls, before a
separate major-one decision.

The requirements for publishing ABI major 1 are

- ordinary Rust tests for every safe conversion and state transition;
- compile-time assertions for intended `Send`/`Sync` properties;
- Miri coverage of the project-authored pointer and handle helpers where Miri
  can model them;
- plain C and C++ compile, link and runtime consumers of the generated header;
- C/C++ size, alignment and field-offset assertions for every shared structure;
- null, undersized, misaligned where testable, overflow, double-use and
  callback-failure cases without deliberately dereferencing an invalid address;
- panic-containment and poisoned-handle tests;
- concurrent decoder calls with distinct workspaces and a callback that detects
  invalid overlap;
- AddressSanitizer and UndefinedBehaviorSanitizer coverage of the complete
  native harness on supported toolchains, plus ThreadSanitizer where supported;
- fuzzing of valid ABI operation sequences and malformed codestream input;
- generated-header drift and exported-symbol allow-list checks;
- shared and static library smoke tests on every claimed platform; and
- the repository's canonical verification.

Sanitisers, Miri and fuzzing are complementary evidence, not proofs. Tests must
not invoke undefined behaviour merely to demonstrate that an invalid pointer
cannot be detected. The C contract remains responsible for pointer provenance
that the callee cannot establish.

## Consequences and deferred decisions

This design keeps unsafe code out of the codec, parser, container and facade
crates; only the separate acceleration crate holds kernel unsafe code. It also
acknowledges the real
trust boundary introduced by C. Rust-owned first-version output costs one copy
in a typical GDAL block read; that is accepted until measurement demonstrates a
need for a direct-output contract. Concurrent source callbacks place a clear
thread-safety obligation on a GDAL VSI adapter, which can initially meet it with
safe serialisation.

The experimental implementation adds and verifies the safe source-backed
inspection operation, including mixed-language concurrent decoder calls with
distinct workspaces and outputs. It resolves the current symbol names,
plain-data layouts, status values, ABI queries and package targets in its
generated header. Major one still requires the remaining gates above and
explicit supported-platform export controls. Beyond the amendments above, a later
increment must not add direct foreign output, asynchronous work, allocation
callbacks or further codec or container admission under the authority of this
record alone.

This contract is based on the Rust Reference's
[C ABI](https://doc.rust-lang.org/reference/items/external-blocks.html),
[representation](https://doc.rust-lang.org/reference/type-layout.html) and
[unwinding](https://doc.rust-lang.org/reference/panic.html#unwinding-across-ffi-boundaries)
guarantees and the Rustonomicon's
[FFI guidance](https://doc.rust-lang.org/nomicon/ffi.html).
[`cbindgen`](https://github.com/mozilla/cbindgen) is a header generator, not a
soundness verifier; correctness remains owned by the boundary design,
implementation review and verification above.
