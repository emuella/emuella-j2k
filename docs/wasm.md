# WebAssembly package

Status: experimental and unpublished. `crates/emuella-j2k-wasm` builds a
WebAssembly module with its JavaScript and TypeScript declarations. No package
is published, no built module is in the repository, and the interface carries no
compatibility promise before the first release.

The package is an adapter over the [Rust facade](rust-api.md). It calls the
facade and adds no codec behaviour: admission, sample values, descriptions and
refusals are the facade's. It inspects, decodes and encodes raw J2K and HTJ2K
codestreams, and JP2 and JPH files.

## Build and load

```sh
sh scripts/build-wasm.sh OUTPUT
```

This needs the pinned Rust toolchain with its `wasm32-unknown-unknown` target,
and the `wasm-bindgen` command of the version that `Cargo.lock` holds. `OUTPUT`
gets the module, its JavaScript, its declarations, a `package.json` marked
private, and the licence files that must stay with the module.

The JavaScript is one ES module for browsers, workers and Node:

```js
import init, { Decoder } from "./emuella_j2k_wasm.js";

await init(); // fetches emuella_j2k_wasm_bg.wasm beside the JavaScript

const decoder = new Decoder(await (await fetch("image.jp2")).arrayBuffer());
try {
  const { width, height, data } = decoder.decodeRgba();
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d").putImageData(new ImageData(data, width, height), 0, 0);
} finally {
  decoder.free();
}
```

In Node, give the module's bytes instead:
`initSync({ module: readFileSync("emuella_j2k_wasm_bg.wasm") })`.

Each call runs to its end on the thread that makes it, and a large image takes
seconds. Work in a worker to keep a page responsive.

The module is 3.5 MB, or 1.0 MB with gzip, and holds the whole codec. Its
JavaScript is 20 kB. Serve the module as `application/wasm`, so that a browser
compiles it while it arrives.

### Example

`crates/emuella-j2k-wasm/example` has a page that encodes a picture as a JP2 or
JPH file and shows such files. It is plain JavaScript in two files:
`worker.mjs` does the work in a worker, and `page.mjs` replaces the worker when
the person cancels or the module stops.

```sh
sh scripts/build-wasm.sh OUTPUT
node crates/emuella-j2k-wasm/example/serve.mjs OUTPUT
```

`serve.mjs` answers this machine alone, at the address that it prints. Any
server of static files does as well, with a page whose only content is
`<script type="module" src="example/page.mjs"></script>` and with `OUTPUT`
beside `example` under the name `package`.

## Decoder

`new Decoder(data)` takes a whole codestream or file: a typed array, a
`DataView`, an `ArrayBuffer` or a `SharedArrayBuffer`. A view gives only its own
bytes. The constructor copies the data and inspects it once.

| Member | Facade operation | Result |
| --- | --- | --- |
| `info` | `inspect` | format, support status, image, codestream kind and container |
| `renderedShape(options)` | `decode_shape` | the shape of the whole rendered image, with the two ICC options below |
| `describe(options)` | `decode_partial_info` and `decode_partial_component_info` | what `decode` would return, without its samples |
| `decode(options)` | `decode_partial`, `decode` or `decode_rendered_partial` | `width`, `height`, `colorModel`, `components` and `planes` |
| `decodeRgba(options)` | `decode` or `decode_rendered_partial` | `width`, `height` and `data`, 8-bit pixels for a canvas |
| `free()` | | releases the copy of the data |

`describe` answers component requests only. For a rendered request it throws
the facade's refusal, if any, and otherwise an `UnsupportedError` with feature
`"component_layout"`, because rendered channels are described only by the
decoded image.

### Options

Options are one object, and every property is optional. `undefined` and `null`
mean the default. The names are those of the [Python
binding](python-binding.md#requests) in camel case, with the same meanings.

| Property | Default | Meaning |
| --- | --- | --- |
| `mode` | `"components"` | `"components"` for native components, or `"rendered"`; `decode` and `describe` only |
| `region` | whole image | `{x, y, width, height}` on the full-resolution reference grid, relative to the image origin |
| `tile` | whole image | `{tileX, tileY}` of one tile |
| `reduce` | `0` | resolution levels to discard |
| `components` | all | source component indices, in output order |
| `maxQualityLayers` | all | a positive leading-layer limit |
| `componentDomain` | `"image"` | `"image"` or `"codestream"` component indices |
| `maxOutputSamples` | 134,217,728 | the most output samples that the call may decode |
| `anyIccProfile` | none | an intent with which to render any ICC profile: `"perceptual"`, `"media_relative_colorimetric"`, `"saturation"` or `"icc_absolute_colorimetric"` |
| `iccBlackPointCompensation` | `false` | whether that rendering compensates for the profile's black point |

As in the facade, a component request does not use the two ICC options.

An unknown name, a value of the wrong type, and a number that is not an integer
in range each throw an `InvalidArgumentError`. Nothing is rounded, wrapped or
parsed from a string.

### Integers

An integer option is a `number` or a `bigint`. A `number` must be a safe
integer, at most 2^53 − 1, because a larger one may already have lost its value;
a `bigint` may use the option's whole range. Every value is checked before it is
narrowed to the width that the codec uses.

Every integer in a result is a `number`. The codec's counts, sizes and
coordinates there are 32 bits or fewer, so each is exact.

### Samples

`planes` has one typed array for each component, of `height` rows of `width`
samples without padding. The array's type holds the component's precision
rounded up to 8, 16 or 32 bits, with its sign: a 12-bit unsigned component gives
a `Uint16Array`, and a 20-bit signed one an `Int32Array`. `components` describes
each plane, and its `arrayType` names the array.

### Canvas pixels

`decodeRgba` renders the image and returns a `Uint8ClampedArray` of red, green,
blue and opacity, which `ImageData` takes. It scales each sample from its own
precision to 8 bits, to the nearest value with halves upwards. A greyscale
sample gives all three colours, an image without opacity is opaque, and
premultiplied colours are divided by their opacity, as `ImageData` requires.

Pixels are in the colours of the rendered image, which `rendered` mode of the
facade [converts to sRGB](jp2-presentation.md) where the file calls for it. That
includes JPH files whose colour is given by [code
points](colour-code-points.md), except the values that it refuses. An image that
renders to anything else, such as CMYK, throws an `UnsupportedError` with
feature `"color_model"`, as do signed samples. `decode` still gives the samples
of such an image.

## Encoding

| Function | Facade operation | Result |
| --- | --- | --- |
| `encode(image, options)` | `encode_general_with` | a raw codestream |
| `encodeFile(image, file, options)` | `encode_general_file` | a JP2 or JPH file |
| `encodeRequirements(image, options)` | `general_encode_requirements` | `componentSamples`, `codeBlocks` and `workingBytes`, with every check that comes before the samples |
| `wrapCodestream(codestream, file)` | `wrap_codestream` | a file that holds the codestream's bytes unchanged |
| `profileLimits(profile)` | the methods of `GeneralEncodeProfile` | `maxFrameBytes` and `maxComponentBytes`, or `null` for either without a limit, with one above 2^53 − 1, or with a zero in the frame rate, which encoding refuses |

Encoded data is a `Uint8Array` of its own. It has the same bytes as the native
encoder's, so the [general encoding guide](general-encode.md) says what each
option means, which combinations are refused and how layers meet their targets.

```js
import init, { encodeFile } from "./emuella_j2k_wasm.js";

await init();
const image = context.getImageData(0, 0, width, height);
const file = encodeFile(
  image,
  {
    format: "jph",
    color: "srgb",
    channels: [
      { channel: 0, kind: "color", association: 1 },
      { channel: 1, kind: "color", association: 2 },
      { channel: 2, kind: "color", association: 3 },
      { channel: 3, kind: "opacity", association: "image" },
    ],
  },
  { componentTransform: true, coding: { blockCoder: "high_throughput" } },
);
```

The rules of the [decoder's options](#options) hold for every object here:
`undefined` and `null` mean the default, an unknown name is refused, and an
integer is a safe integer or a `bigint`. A list is an `Array`.

### Images

| Property | Default | Meaning |
| --- | --- | --- |
| `width`, `height` | required | the image area on the reference grid |
| `origin` | `{x: 0, y: 0}` | where that area starts |
| `precision` | the array's | the precision of the samples, 1 to 27 bits; an array of 32-bit items needs it |
| `data` | | one array with the samples of every component, all of the image's size |
| `layout` | `"interleaved"` | whether `data` has component after component in each pixel, or `"planar"` |
| `components` | | instead of `data`, an array for each component, or an object as below |

`data` holds as many components as its length is multiples of `width` by
`height`. An `ImageData` is such an image, of red, green, blue and opacity. Its
`colorSpace` is not looked at: `color` below must say what the samples are.

The arrays are any of `Uint8Array`, `Uint8ClampedArray`, `Int8Array`,
`Uint16Array`, `Int16Array`, `Uint32Array` and `Int32Array`, whose type tells
whether the samples are signed. Their rows have no padding. A sample outside its
precision is refused, never clipped or masked. An array of another length than
the image needs is refused, as are arrays of floating-point numbers or of
`bigint`.

A component's own object has:

| Property | Default | Meaning |
| --- | --- | --- |
| `samples` | required | its array |
| `precision` | the image's | its precision |
| `separation` | `{horizontal: 1, vertical: 1}` | the distance between its samples on the reference grid |
| `quantization`, `guardBits`, `coding` | the options' | its own coding |
| `region` | none | [samples to code before all others](general-encode.md#region-of-interest): `{x, y, width, height}` from its first sample, or `{mask}`, a `Uint8Array` with one byte for each sample that is not zero inside the region |

### Encoder options

| Property | Default | Meaning |
| --- | --- | --- |
| `coding` | `{}` | levels and code-blocks, of every component without its own |
| `quantization` | `"reversible"` | `"reversible"`; one `{exponent, mantissa}` from which the others derive; or an array of them for LL, then HL, LH and HH of each level from the coarsest |
| `guardBits` | the encoder's choice | 0 to 7 |
| `progression` | `"LRCP"` | `"LRCP"`, `"RLCP"`, `"RPCL"`, `"PCRL"` or `"CPRL"` |
| `componentTransform` | `false` | transform components 0 to 2 |
| `tileSize`, `tileOrigin` | one tile, `{x: 0, y: 0}` | the tile grid, as `{width, height}` and `{x, y}` |
| `tileParts` | `"single"` | `"single"`, `"by_resolution"` or `"by_component"` |
| `progressionVolumes` | `[]` | `{progression, resolutions, components, endLayer}` for every tile, where each range is `{first, end}` and leaves `end` out |
| `tileProgressions` | `[]` | `{tile, volumes}` for tiles that differ |
| `startOfPacket`, `endOfPacketHeader`, `tilePartLengths`, `packetLengths` | `false` | write the SOP, EPH, TLM and PLT markers |
| `packetHeaders` | `"bit_stream"` | `"bit_stream"`, `"main_header"` or `"tile_part_headers"` |
| `comments` | `[]` | a string for text, which ISO/IEC 8859-15 must hold, and bytes for binary data |
| `layers` | one layer | `{kind, values}` with a number for each layer |
| `profile` | none | `{name, frameRate: {frames, seconds}}`, where `name` is `"cinema_2k"` or `"cinema_4k"` |
| `maxWorkingBytes` | 2,147,483,648 | the most working storage in the module |
| `maxOutputBytes` | 2,147,483,647 | the longest codestream |

`coding` has `decompositionLevels` (5), `codeBlockSize` (64 by 64),
`codeBlockStyle`, `blockCoder`, `htPasses` and `precincts`. A size is
`{width, height}`, each a power of two. The style lists any of `"bypass"`,
`"reset_contexts"`, `"terminate_each_pass"`, `"vertically_causal"`,
`"predictable_termination"` and `"segmentation_symbols"`. The block coder is
`"classic"`, or `"high_throughput"` or `"mixed"` for HTJ2K, and `htPasses` of
those two is `"cleanup"` or `"refinement"`. `precincts` is one size for every
resolution level, or an array with one for each from the lowest.

The kinds of `layers` are `"passes"`, `"bytes"`, `"millibits_per_sample"` and
`"psnr_millidecibels"`. `null` among the values stands for every coding pass, in
all but `"millibits_per_sample"`.

A `profile` sets no other option. An image or option that breaks a constraint of
the [profile](general-encode.md#digital-cinema-profiles) throws an
`InvalidArgumentError`, and `layers: {kind: "bytes", values: [null]}` asks for
the best frame that the profile has room for.

### Files

| Property | Default | Meaning |
| --- | --- | --- |
| `color` | required | `"grayscale"`, `"srgb"`, `"sycc"`, `"unspecified"`, or `{kind, profile}` with an ICC profile, where `kind` is `"restricted_icc"` or `"any_icc"` |
| `format` | `"jp2"` | `"jp2"`, or `"jph"`, which HTJ2K needs |
| `palette` | none | `{columns, entries, mapping}` |
| `channels` | `[]` | `{channel, kind, association}` for every channel, or nothing where the channels are the colours in order |
| `captureResolution`, `displayResolution` | none | as `Decoder.info` gives them |
| `metadata` | `[]` | boxes in the file's order: `{kind: "xml", document}`, `{kind: "uuid", id, data}`, `{kind: "uuid_info", ids, url}` and `{kind: "intellectual_property", data}` |
| `header` | none | `{width, height, components}` that the codestream must agree with |

`color` says what the channels are, and converts nothing. The kind of a channel
is `"color"`, `"opacity"`, `"premultiplied_opacity"`, `"application_defined"` or
`"unspecified"`. Its association is the number of a colour, from 1, `"image"` or
nothing. `columns` and a header's `components` have a `{precision, signed}`
each. `entries` has an array with one value for each column, and `mapping` one
`{component, column}` for each channel, without `column` where the palette does
not change the component. A UUID is 16 bytes, and other contents of boxes are
bytes in any form that the decoder takes; the package parses no XML.

## Errors

The codec's refusals and this package's are instances of `Error` whose `name`
is one of these:

| `name` | Meaning |
| --- | --- |
| `InvalidArgumentError` | the options, or the type or length of the data, are wrong |
| `SampleRangeError` | a sample to encode is outside its precision; `component`, `x` and `y` say which |
| `LayerTargetError` | the layer numbered `layer`, from 0, cannot meet its `target`: its headers alone take `needed` bytes, or every coding pass reaches only `reached` thousandths of a decibel; the other is `null` |
| `InvalidInputError` | the codestream or file is damaged, truncated or not JPEG 2000 |
| `UnsupportedError` | valid but not supported; `feature` names what, as in the Python binding |
| `ResourceLimitError` | a limit would be exceeded, or the module or the browser has no memory for the data or the result |
| `InternalError` | the module stopped, or a defect in this package |

Choose by `name` and `feature`, not by the message. An exception that the
caller's own object throws while it is read passes through unchanged. Calling a
decoder after `free()` throws a plain `Error`, but do not rely on it: after
some 8,000 such calls the instance refuses every call. A getter among the
options may use the package, but must not free the decoder whose call reads it.

The codec reports most storage that it could not have as an `InvalidInputError`,
as it does natively. Its message says that a size overflowed the parser's
limits, or that some bytes could not be allocated. If a valid image fails so,
decode less of it at a time, or encode it in tiles.

### After an InternalError

A panic in the codec, or memory or stack running out where the codec cannot
report it, stops the module in the middle of its work. The call throws an
`InternalError` whose `cause` is the engine's error. The instance never gives
another picture: every later call on it throws as well.

If memory runs out where no `InternalError` can be made, the engine's
`WebAssembly.RuntimeError` emerges itself. Treat it in the same way.

After either, drop its decoders and load a new instance. The simplest way is to
terminate the worker and start another. Without one, import the JavaScript again
under another query string, such as `import("./emuella_j2k_wasm.js?2")`, and
initialise that; `init` on the same import returns the stopped instance.

## Memory

The module has its own memory, of at most 4 GiB. Only a `Decoder` holds any of
it between calls: its copy of the data and what inspection found. `free()`
releases that, as `using` does where the engine has it. Otherwise the garbage
collector does at some later time, so call `free()` for large inputs.

The functions that encode copy their arrays and keep nothing. The caller may
change the arrays afterwards.

Everything that a method or function returns belongs to JavaScript. It stays
valid after later calls and `free()`, can be changed, and can be transferred to
another thread.

A WebAssembly memory never shrinks. The module reuses what earlier calls
released, so it stays at the size that the largest call needed. To return that
memory to the system, drop the instance, or its worker.

### Limits

| Limit | Value | Beyond it |
| --- | --- | --- |
| input | 2,147,483,647 bytes, the most that one allocation can hold | `ResourceLimitError` |
| each array of samples to encode | the same | `ResourceLimitError` |
| `maxWorkingBytes`, to encode | 2,147,483,648 bytes by default, for all storage but the copy of the arrays and the result | `ResourceLimitError`, before any sample is copied if the image's shape alone needs more |
| `maxOutputBytes`, to encode | 2,147,483,647 bytes by default | `ResourceLimitError`, before any comment is copied if the comments alone need more |
| `maxOutputSamples`, to decode | 134,217,728 samples in all components by default; the facade's own bounds apply above it | `ResourceLimitError` |

The default admits an RGB image of 44 megapixels. It is lower than the native
default because the address space is 4 GiB. On generated 8-bit RGB images, the
module's memory, with the input in it, peaked at about 5 bytes for each output
sample in one tile, 479 MiB for 33 megapixels. In tiles of 1,024 by 1,024,
`decode` needed a quarter of that and `decodeRgba` a half. The result needs its
own memory outside the module as well. Set a lower limit for untrusted files on
small devices, and decode large images by `region` or with `reduce`.

Encoding generated 8-bit RGB images took about 5.5 bytes of the module's memory
for each sample in one tile, 509 MiB for 33 megapixels, with the copy of the
samples in it. With a quality target for high-throughput code-blocks it took 9.
In tiles of 1,024 by 1,024 it took 2.4 for that image. `encodeRequirements`
gives the `workingBytes` that are known before the samples are coded. They are a
little fewer than the native facade says for the same image, because pointers
are half as long here.

## Left out

- Threads: a call uses one thread, and `maxThreads` is not an option. Several
  workers, each with its own instance, decode at the same time.
- WebAssembly SIMD: the scalar code of the native codec runs.
- Reading a source as needed, and cancelling a call. Terminating the worker
  stops one.
- Decoding into the caller's array, and reading the XML, UUID and other metadata
  boxes of a file.
- Reading the [code points](colour-code-points.md) of a JPH file's colour as
  values, and writing them. Such a file is still rendered.
- JPX and Motion JPEG 2000 files, whose [names here](adapters.md) are settled and
  not built, and JPIP. A JPX file that is a JP2 file too is read as the JP2 file
  that it is, and nothing says which rules of JPX it breaks. Raw codestreams that use extensions
  of Part 2 decode as they do natively, but this page makes no promise of them.

## Tests

`sh scripts/check-wasm.sh`, which the canonical gate and hosted CI run, builds
the package and tests it in Node with plain scripts. The project-authored
fixtures of the Python binding are its inputs.

- `tests/decode.mjs` compares every description, sample and refusal with the
  native facade's: the binding's own cases, every stream that the encoder's
  cases write under several requests, and truncated and altered copies. It works
  out canvas pixels from the native samples in exact arithmetic.
- `tests/encode.mjs` compares encoded bytes, refusals and requirements with the
  native facade's, on the binding's own cases and on more regions of interest. It
  also covers the forms of images and options, and sizes beyond 32 bits.
- `tests/interface.mjs` covers the forms of input and options of the decoder,
  sizes beyond 32 bits, every kind of refusal and who owns a result.
- `tests/declarations.mjs` shows that the declarations export what the module
  does, and that the module takes every property that they offer. Where the
  machine has `tsc` or Deno, or `EMUELLA_TSC` names a compiler, that also checks
  `tests/types.mjs` and the example. Otherwise the test prints that it did not.
- `tests/example.mjs` runs the example's worker and server in Node.
- `tests/memory.mjs` shows that memory does not grow over repeated calls. It
  leaves the module little memory and accepts only a right result or an error,
  and a build with the `fault-injection` feature panics to show what follows.

No test here runs a browser. The example was tried by hand in headless
Chromium 151: it encoded a picture with opacity to JP2 and JPH, with and
without loss, showed the files, reported a damaged one, and went on after a
cancelled call. No other browser was tried.
