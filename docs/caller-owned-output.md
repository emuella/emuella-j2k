# Caller-owned full-image output

Use `decode` for owned `Image` storage. Use `decode_shape` with the intended
`DecodeOptions` before constructing an `ImageViewMut` for `decode_into`.
The [API map](rust-api.md) links both to their defining Rust contracts.
Discovery does not reconstruct image samples and cannot prove that later
packet or sample decoding will succeed.

## Discover, size and decode

This complete program uses the same supported 8 × 8 unsigned greyscale
lossless JP2 profile as [getting started](getting-started.md). It discovers
native interleaved output, adds three padding bytes per row, compares decoded
rows with owned output and checks padding. It creates every input in memory.
Paste it into `src/main.rs` of the application configured by the
[source dependency instructions](../README.md#get-started), then run `cargo run`.
Documentation verification executes it.

```rust
use emuella_j2k::{decode, decode_into, decode_shape, encode, ColorModel,
    ComponentLayout, DecodeMode, DecodeOptions, EncodeOptions, ImageData,
    ImageInfo, ImageView, ImageViewMut, SampleFormat};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let samples: [u8; 64] = std::array::from_fn(|index| index as u8);
    let input_info = ImageInfo::new(8, 8, 1, SampleFormat::U8,
        ColorModel::Grayscale, ComponentLayout::Interleaved)?;
    let bytes = encode(ImageView::Interleaved {
        info: &input_info, samples: &samples, stride_bytes: 8,
    }, &EncodeOptions::default())?;
    let options = DecodeOptions::default()
        .with_mode(DecodeMode::Components)
        .with_target_layout(ComponentLayout::Interleaved);
    let shape = decode_shape(&bytes, &options)?;
    // This example is deliberately a uniform, unit-sampled U8 profile.
    assert_eq!(shape.sample_format, SampleFormat::U8);
    assert_eq!(shape.byte_order, None);
    assert_eq!((shape.width, shape.height, shape.output_components), (8, 8, 1));
    let target_info = ImageInfo::new(shape.width, shape.height,
        shape.output_components, shape.sample_format, shape.color_model,
        shape.layout)?;
    let row_bytes = usize::try_from(shape.width)?
        .checked_mul(usize::from(shape.output_components)).ok_or("row overflow")?;
    let stride_bytes = row_bytes.checked_add(3).ok_or("stride overflow")?;
    let capacity = stride_bytes.checked_mul(usize::try_from(shape.height)?)
        .ok_or("capacity overflow")?;
    let mut storage = vec![0xa5; capacity];
    {
        let mut target = ImageViewMut::Interleaved {
            info: &target_info, samples: &mut storage, stride_bytes,
        };
        decode_into(&bytes, &mut target, &options)?;
    } // End the mutable borrow before reading or reusing storage.
    let owned = decode(&bytes, &options)?;
    let ImageData::Interleaved(compact) = owned.data else {
        panic!("requested interleaved output");
    };
    assert_eq!(compact, samples);
    for (padded, expected) in storage.chunks_exact(stride_bytes)
        .zip(compact.chunks_exact(row_bytes)) {
        assert_eq!(&padded[..row_bytes], expected);
        assert!(padded[row_bytes..].iter().all(|&byte| byte == 0xa5));
    }
    Ok(())
}
```

Change the three padding bytes to five for a simple storage variation.
The active row width remains eight bytes. `decode_into` takes output layout
from `ImageViewMut::Planar` or `Interleaved`, overriding `options.target_layout`
for execution; use matching options during discovery so the description agrees.
The target's `ImageInfo` must match resolved dimensions, output component count,
sample format, colour model and layout. Metadata from `inspect` describes the
input and is not a substitute for output discovery, especially for mapped JP2.

## Storage and descriptors

| Type or field | Caller-visible contract |
|---|---|
| `ImageInfo` | Reference-image `width`, `height`, `components`, `sample_format`, `color_model`, `layout`. `new` checks nonzero geometry/count; it does not establish encoder or decoder support. |
| `SampleFormat` | Precision `bits_per_sample`, `signed` and `byte_order`. One-byte samples have no byte order; multi-byte samples require one. Constructors admit 1–38-bit descriptors, which is wider than any individual codec profile. |
| `ComponentLayout` | `Planar`: one byte plane per output component. `Interleaved`: samples for each pixel stored in output-component order. |
| `DecodeShape` | Resolved `width`, `height`, original `codestream_components`, `colour_channels` (rendered count or native count before selection), actual `output_components`, `sample_format`, `layout`, `byte_order`, `color_model`, `mode`. Use actual output count to size output. |
| `Image` / `ImageData` | Owned `info`, ordered `component_info`, and `Planes(Vec<Vec<u8>>)` or `Interleaved(Vec<u8>)`. Uniform output rows are tightly packed; native plane size follows its component descriptor. |
| `ComponentInfo` | Ordered source index (or `None` for rendered channels), native dimensions/origins, sampling separations and sample format. Reference-image geometry need not be native-plane geometry. |
| `Plane` / `PlaneMut` | Borrowed immutable/mutable byte samples with per-plane width, height, byte stride and format. `new` validates the plane's declared storage; it does not validate a whole decode request. |
| `ImageView` / `ImageViewMut` | Borrowed whole-image inputs/outputs, with matching info and either a plane slice or interleaved bytes/stride. Buffers remain caller-owned; Rust borrows govern when they may be accessed or reused. |

For the selected U8 interleaved path, `row_bytes = width × output_components`.
For uniform planar output, each row contains `width` samples; a planar target
needs one matching `PlaneMut` per component. Strides are **bytes**, may exceed
active row bytes, and must be at least the active row size. Each buffer needs
at least `stride_bytes × height` bytes, including padding after the last row.
Use checked arithmetic and an application allocation policy before allocating
from untrusted dimensions. Extra row padding is preserved on successful
decode in the selected profile.

U8 is unsigned one-byte storage. `U16_LE`, `U16_BE`, `I16_LE` and `I16_BE`
name two-byte formats with explicit signedness and byte order. Intermediate
9–16-bit native precision uses two-byte storage; it is not bit-packed.
Output must use the discovered format; `decode_into` does not accept an
arbitrary endianness or precision conversion. See
[Part 1 precision](part1-precision.md) for exact admitted formats and
[native grids](decoding-profiles.md#full-native-component-grids) when precision,
signedness or sampling differs across components. The uniform sizing formula
above is deliberately scoped to this example.

### Per-component planes

When the selected components differ in precision, signedness or sampling,
size a planar target from per-component descriptors instead of the shape.
`decode_component_info` returns the full-image descriptors for a planar
`DecodeMode::Components` request that the general Part 1 path serves, which
is every one for a classic Part 1 codestream that no domain adapter answers,
including the
[subsampled full native grids](decoding-profiles.md#subsampled-full-native-grids)
and component zero of the native HTJ2K component grid, and
`decode_partial_component_info` returns those of a partial request. Each
descriptor gives that plane's width, height and sample format; build each
`PlaneMut` from its own descriptor and keep `ImageViewMut::Planar::info` equal
to the shape's reference description.
Each plane is checked against its descriptor before any sample is written.
`decode_component_info` returns `Unsupported` with `ComponentLayout` for
interleaved and rendered requests, and for component requests that another
profile serves. Use [rendered channel discovery](jp2-presentation.md#discovering-rendered-channels)
to check each output format. A rendered image with mixed channel formats
requires owned planar output. The classic P0.10 and P0.13 component-zero
admissions and the
[high-component admission](decoding-profiles.md#high-component-native-output)
return transformed component zero alone, so their one plane is component
zero's own grid as the shape reports it, even where the image's other
components are sampled on a different grid.

## Validation, failures and reuse

Invalid declared geometry, layout, format, stride or target-info agreement
returns `InvalidParameter`. An otherwise declared buffer shorter than required
returns `BufferTooSmall { required, provided }`. Malformed/truncated input and
unsupported requests have separate structured errors; see
[error handling](error-handling.md). Multiple defects have no promised error
precedence or stable diagnostic wording. Three planar targets that do not
match their component descriptors once returned `Unsupported` or
`InvalidInput`; [changed error variants](error-handling.md#changed-error-variants)
lists them.

Successful shape discovery can be followed by decode failure. There is no
general atomic-on-error promise for all `decode_into` profiles. The general
Part 1 path writes into the target only
after every needed tile has decoded, so a failed or cancelled request that it
serves leaves the target unchanged; see
[general Part 1 decode](general-part1-decode.md#reconstruction-and-tile-assembly).
The selected independent U8 full-image profile has the maintained
[native-plane publication contract](native-planes.md#atomic-full-image-publication-contract).
[JP2 mapped presentation](jp2-presentation.md) and
[eight-component coding](native-eight-components.md) own their distinct
publication guarantees.

| Operation | Publication on failure |
|---|---|
| `decode_into`, `decode_partial_into` and their workspace variants | General Part 1 component writes wait for all required tiles. The same guarantee applies with or without retained scratch. Use the profile contracts above for other full-image writes. |
| `decode_rendered_partial_into` | Decoding and rendering must complete before the caller's storage changes. Mixed channel formats are refused. |
| `execute_prepared_part1_decode` | Validates planar rows before tile decoding. Failure, including a read error, leaves them unchanged. |
| `SourceDecoder::decode_into`, `decode_into_with_stop` and `decode_into_with_work` | A failed or cancelled request leaves the target unchanged. Use the layout from the request itself. |

`decode_into_with_workspace` and `decode_partial_into_with_workspace`
can retain scratch for direct writes. Copying an owned presentation result
uses no caller scratch. A raw Part 2 decode can use the workspace in either
mode. With `std`, `Part1DecodeWorkspace` retains up to 64 MiB by capacity.
Without `std` it retains nothing. `clear()` keeps the capacity. Drop the
workspace to release it. The compatibility setting
`set_lossy_ht_spatial_region_memory_limit` records a value only, so use
[request limits](rust-api.md#caller-decode-limits) to budget output.
Caller storage does not guarantee zero allocations or copies. See
[choosing a decoder](rust-api.md#choosing-a-decoder) for execution and reuse.
