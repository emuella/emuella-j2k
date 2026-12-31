# Structured errors and inspection boundaries

Application operations return `Result<T, J2kError>`. Match the error variant
and relevant structured fields; diagnostic strings are for people and are not
a stable parsing contract. `J2kError`, `UnsupportedFeature`, `SupportStatus`
and `InputFormat` are non-exhaustive: a later release can add a variant, so an
exhaustive `match` needs a wildcard arm. Inputs and options with several defects have no
promised error precedence. Start at the [API map](rust-api.md) and choose a
[supported input and request](supported-profiles.md).

## Invalid input and unsupported requests

This complete program creates a supported image in memory. It distinguishes
empty/truncated input, malformed container bytes, readable metadata followed by
an unsupported requested operation, invalid caller geometry and insufficient
caller storage. Paste it into `src/main.rs` with the
[facade dependency](../README.md#get-started) and run `cargo run`.
Documentation verification executes its variant assertions.

```rust
use emuella_j2k::{decode, encode, inspect, ColorModel, ComponentLayout,
    ComponentSelection, DecodeOptions, EncodeOptions, ImageInfo, ImageView,
    InspectOptions, J2kError, PlaneMut, SampleFormat};

fn main() -> Result<(), J2kError> {
    assert!(matches!(inspect(&[], &InspectOptions::default()),
        Err(J2kError::TruncatedInput { .. })));
    let samples = [42_u8; 64];
    let info = ImageInfo::new(8, 8, 1, SampleFormat::U8,
        ColorModel::Grayscale, ComponentLayout::Interleaved)?;
    let bytes = encode(ImageView::Interleaved {
        info: &info, samples: &samples, stride_bytes: 8,
    }, &EncodeOptions::default())?;
    let metadata = inspect(&bytes, &InspectOptions::default())?;
    assert!(metadata.image.is_some());
    // Default mode is rendered: explicit source-component selection is unsupported.
    let request = DecodeOptions::default()
        .with_requested_components(ComponentSelection::Indices(vec![0]));
    assert!(matches!(decode(&bytes, &request),
        Err(J2kError::Unsupported { .. })));
    let mut malformed = bytes.clone();
    malformed[8] ^= 1; // Corrupt the project-created JP2 signature payload.
    assert!(matches!(inspect(&malformed, &InspectOptions::default()),
        Err(J2kError::InvalidInput { .. })));
    assert!(matches!(ImageInfo::new(0, 8, 1, SampleFormat::U8,
        ColorModel::Grayscale, ComponentLayout::Planar),
        Err(J2kError::InvalidParameter { .. })));
    let mut short = [0_u8; 63];
    assert!(matches!(PlaneMut::new(&mut short, 8, 8, 8, SampleFormat::U8),
        Err(J2kError::BufferTooSmall { required: 64, provided: 63 })));
    Ok(())
}
```

Readable structure and supported pixel requests are different observations.
The original bytes are structurally inspectable; the explicit source selection
in rendered mode is rejected without making those bytes malformed. The corrupted
signature is an input defect. A successful `inspect`, `SupportStatus::Supported`
or `decode_shape` does not prove every requested mode, component selection,
packet reconstruction or sample value will succeed.

A tile can run out of packets even when the declared tile-part lengths agree
with the file and the end marker is present. Decoding still returns
`InvalidInput`. The diagnostic now identifies the missing packets and their
tile. An arithmetic overflow is a separate cause of `InvalidInput`. Both map
to `EMUELLA_J2K_STATUS_INVALID_INPUT` in C and `InvalidInputError` in Python
and JavaScript. A packet body cut short during a byte read can still give
`TruncatedInput` in Rust.

## Error variants

| Variant | Structured context and response |
|---|---|
| `InvalidParameter { parameter, message }` | Caller description or option is invalid. Check dimensions, sample format, stride and option combinations. |
| `InvalidInput { offset, message }` | Input fails structural or reconstructed-data validation; offset is optional. Do not retry it as a supported image based only on earlier inspection. |
| `Source { offset, requested, available, message }` | Positioned source read failed with byte-range context. Source-based integrations own their I/O policy. |
| `TruncatedInput { needed, remaining }` | Input is incomplete for the attempted operation. `needed` reports additional required bytes at that failure, not a full-file length predictor. |
| `Unsupported { feature, detail }` | Input feature or requested combination is outside the implemented route. Choose another documented request or report the missing capability. |
| `BufferTooSmall { required, provided }` | Declared byte storage is insufficient. Discover and validate the intended output, then size its rows and capacity. |
| `LimitExceeded { limit, requested, maximum }` | The request, or with `InspectOptions::limits` the full native decode, needs more than a caller-selected `DecodeLimits` budget. It is reported before decode work begins. Reduce the request or raise the budget; it says nothing about input validity. From the [general encoder](general-encode.md#refusals), an image needs more than a `GeneralEncodeControl` limit, which `limit` names, or more tiles, packets or the like than the encoder writes. Under a [cinema profile](general-encode.md#digital-cinema-profiles) it can also be a finished codestream above the bytes that the profile lets a frame or one component have. Coded data may reach a limit after encoding begins; `requested` is then what was needed at that point. From `read_file_metadata`, `read_source_file_metadata`, `SourceFileDecoder`, `DataBinIndex` or `read_jpx`, the file needs more than the field of its limits that `limit` names. From `compose_jpx`, one picture needs more than the field of `JpxFrameLimits` that `limit` names, which can be found once some of its layers are decoded. |
| `SampleOutOfRange { component, x, y }` | The general encoder found a sample that its component's declared precision and sign cannot hold, at that column and row of the component's plane. Correct the samples or the declared precision; none is clamped. |
| `Cancelled` | A `_with_stop` decode, or a general encode with a `stop` flag, found the flag set and stopped. Nothing was returned or written to caller-owned output. It says nothing about input validity. |
| `AllocationFailed { bytes }` | Storage could not be had: the system refused it, or it is more than one allocation of the platform can hold. `bytes` is what was asked for, where the operation can say. It says nothing about input validity. Decode a smaller region or fewer components at a time, or try again where there is more storage. See [storage that cannot be had](#storage-that-cannot-be-had). |
| `InternalInvariant { message }` | An internal consistency check failed. Report a reproducible case rather than treating it as normal support admission. |

`UnsupportedFeature` names `InputFormat`, `OutputFormat`, `ContainerBox`,
`MarkerSegment`, `ProgressionOrder`, `WaveletTransform`, `EntropyCoder`,
`ColorModel`, `ComponentLayout`, `PartialDecodeMode` and `IncrementalInput`.
These are broad categories, not a complete feature-support matrix. Some
unsupported option combinations use a category such as `ComponentLayout`;
derive permitted combinations from their maintained contracts.

`SupportStatus::Unsupported` and `Unknown` are metadata values returned by a
successful inspection, whereas `J2kError::Unsupported` is an operation failure.
Disabling `InspectOptions::classify_support` produces `Unknown` rather than an
approval. Best-effort compatibility does not remove these distinctions.

For caller output, validation failure and reconstruction failure have different
implications. Use the [caller-output guide](caller-owned-output.md#validation-failures-and-reuse)
and the selected profile's publication contract; no general unchanged-buffer
or transactional decode guarantee follows from the error type.

## Storage that cannot be had

Three failures can follow from an image that is too large, and each has a
variant of its own:

- a size that overflows the codec's arithmetic describes no image that this
  platform can address, and is `InvalidInput`, or `InvalidParameter` for a
  caller's own description;
- a size above a budget that the caller stated is `LimitExceeded`; and
- storage that could not be had is `AllocationFailed`.

A size taken from a damaged header can lead to any of them. `AllocationFailed`
is therefore no proof that the input is sound, only that the input was not the
reason for the failure.

The codec checks the allocations that hold a decoded picture: its samples and
coefficients, the state of its precincts and code-blocks, and the coded data,
headers and contents of boxes that it copies. When reading a codestream from a
slice or a positioned source it also checks storage for marker segments and
their payloads, the lists of tiles and tile-parts, and the indexes used to
resolve header overrides. The
[general encoder](general-encode.md) checks those for its samples, coefficients
and output, and the writers of JPX files and movies check those for the file.
For each code-block, the codec checks the storage of assembled codewords,
coefficients, classic Tier 1 coding state, pass lengths and distortion
estimates. It also checks HT sample state, the copy of the MagSgn prefix,
the native decoder's prepared MagSgn bytes and stuffing offsets, and the
HT cleanup and refinement encoders' storage. A refusal reaches the application
as `AllocationFailed`. The working buffers can be reused after a refusal.

In the low-level `emuella-j2k-ht` crate, use `try_encode_ht_cleanup_block`
to distinguish `HtCleanupBlockError::AllocationFailed` from a coding error.
The original `encode_ht_cleanup_block` keeps its exhaustive error type and
returns `HtCleanupEncodeError::UvlcValueTooLarge` for refused storage.
No admitted coefficient can produce a U-VLC residual that large.

Encoders and decoders check the working storage for wavelet transform lines,
including each worker's scratch. A decoder worker that cannot grow its
column buffer into a strip continues one column at a time. If the decoder
cannot reserve a window plan or its scratch, it can still synthesise from a
whole coefficient plane where one is available. A request that needs the
window reports `AllocationFailed` when that storage is refused.

The main allocations that are not checked are:

- copies made with `Clone` and lists returned by convenience methods such as
  `Codestream::effective_coding_styles`;
- the lists that describe the boxes of a file, which grow with the number of
  its boxes, tracks, edits and other entries, and which are all that opening a
  movie in Rust allocates;
- a request to the allocator to make an allocation smaller;
- copies of a caller's options, such as the metadata, colour profiles and lists
  of a file to write, other than the arrays and lists named below and those of
  `part2` in JavaScript;
- small ones, such as those of a message or a plan; and
- some for the samples and coded data of the other encoders, `encode` among
  them.

Where storage for one of these cannot be had, the Rust runtime ends the
process, or in WebAssembly the module. On a system that promises more memory
than it has, as Linux commonly does, no allocation may be refused, and the system
may end the process later. Windows promises no more than it has, so there an
allocation is refused instead.

To keep an untrusted file from asking for much, set budgets; do not wait for
`AllocationFailed`.

The language bindings report it as their limit error, with a mark of its own:

| Interface | Storage that could not be had | A stated limit |
|---|---|---|
| C | `EMUELLA_J2K_STATUS_RESOURCE_LIMIT`, and `emuella_j2k_error_allocation_failed` gives 1 | the same status, and 0 |
| Python | `AllocationFailedError`, a `ResourceLimitError` | `ResourceLimitError` itself |
| JavaScript | `ResourceLimitError` whose `allocationFailed` is `true` | the same name, and `false` |

The JPIP crates pass it on. `CatalogueError::Image` and `ClientError::Image` of
`emuella-jpip-http` hold the `J2kError`, so an `Image` of the client is not always
the server's fault. Where the codec has no storage for what a server reads of an
image, the server answers with status 500, as for any image that it cannot read,
or ends a response that it has begun with an unspecified reason. `Error::Limit` of
`emuella-jpip`, and `ClientError::Limit` and `CacheFull`, are stated limits and
never storage. The requests, responses and cache of these crates are not checked,
but have limits.

## Changed error variants

Storage that could not be had was `InvalidInput`, with a message about a size
that overflowed or an allocation, and for a few requests `Unsupported` or
`InternalInvariant`. It is now `AllocationFailed` for each of them. In C such a
failure changes from `EMUELLA_J2K_STATUS_INVALID_INPUT` to
`EMUELLA_J2K_STATUS_RESOURCE_LIMIT`, in Python from `InvalidInputError` to
`AllocationFailedError`, and in JavaScript from `InvalidInputError` to
`ResourceLimitError`. Sizes that overflow and damaged input are reported as
before.

Where Python's `Mj2Movie` could not have storage for its file, it raised
`ResourceLimitError`; `AllocationFailedError` is one, so a handler for the former
still catches it. A few failures in JavaScript were `ResourceLimitError` already,
and now have an `allocationFailed` of `true`. These ended the process, or in Python
could raise pyo3's `PanicException`, and now fail as other storage does:

- in every interface, joining the pieces of a codestream of a JPX file, and
  copying the header of a source or the contents of a file's boxes;
- some copies of files, samples, results and the arrays of `Part2` in Python; and
- in C, the lists of a movie's edits and of the structures of an encode.

The following requests also failed before and still fail, but now return a
different variant. Each passes `decode_into` or `decode_into_with_workspace` a planar
caller-owned target for a `DecodeMode::Components` request, and a target
plane does not match its component's descriptor. Both entry points validate
targets the same way.

| Request | Earlier variant | Current variant |
|---|---|---|
| The general Part 1 path serves a selection whose components differ in precision or signedness, and a target plane takes the single sample format that the shape reports instead of its component's format | `Unsupported` with `ComponentLayout` | `InvalidParameter` naming `plane.sample_format` |
| The general Part 1 path serves a selection with subsampled components, and a target plane for a subsampled component has the reference image's dimensions | `InvalidInput`, from the copy into the target | `InvalidParameter` naming `plane` |
| The request is for a [subsampled full native grid](decoding-profiles.md#subsampled-full-native-grids), and a target plane has the reference image's dimensions instead of its component's | `InvalidInput` | `InvalidParameter` naming `plane` |

The change came with caller-owned output that follows component
descriptors. Planar targets sized from `decode_component_info` are now
filled, and each plane is checked against its own descriptor before any
sample is written. A plane that does not match is therefore an invalid
caller declaration, not an unsupported layout or an input defect. Only
requests that already failed are affected. `J2kError` is non-exhaustive and
its variants carry no promised precedence, so code that matched the earlier
variants for these requests should match `InvalidParameter`, or size each
plane from its descriptor as the
[caller-output guide](caller-owned-output.md#per-component-planes) shows.
