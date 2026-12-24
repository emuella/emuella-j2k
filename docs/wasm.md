# WebAssembly package

Status: experimental and unpublished. `crates/emuella-j2k-wasm` builds a
WebAssembly module with its JavaScript and TypeScript declarations. No package
is published, no built module is in the repository, and the interface carries no
compatibility promise before the first release.

The package is an adapter over the [Rust facade](rust-api.md). It calls the
facade and adds no codec behaviour: admission, sample values, descriptions and
refusals are the facade's. It inspects and decodes raw J2K and HTJ2K
codestreams, and JP2 and JPH files. It does not encode yet.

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
seconds. Decode in a worker to keep a page responsive.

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
facade [converts to sRGB](jp2-presentation.md) where the file calls for it. An
image that renders to anything else, such as CMYK, throws an `UnsupportedError`
with feature `"color_model"`, as do signed samples. `decode` still gives the
samples of such an image.

## Errors

The codec's refusals and this package's are instances of `Error` whose `name`
is one of these:

| `name` | Meaning |
| --- | --- |
| `InvalidArgumentError` | the options or the type of the data are wrong |
| `InvalidInputError` | the codestream or file is damaged, truncated or not JPEG 2000 |
| `UnsupportedError` | valid but not supported; `feature` names what, as in the Python binding |
| `ResourceLimitError` | a limit would be exceeded, or the module or the browser has no memory for the data or the result |
| `InternalError` | the module stopped, or a defect in this package |

Choose by `name` and `feature`, not by the message. An exception that the
caller's own object throws while it is read passes through unchanged. Calling a
decoder after `free()` throws a plain `Error`, but do not rely on it: after
some 8,000 such calls the instance refuses every call. A getter among the
options may use the package, but must not free the decoder whose call reads it.

The codec reports most storage that it could not have as an `InvalidInputError`
whose message says that a size overflowed the parser's limits, as it does
natively. If a valid image fails so, ask for less of it at a time.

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

Everything that a method returns belongs to JavaScript. It stays valid after
later calls and `free()`, can be changed, and can be transferred to another
thread.

A WebAssembly memory never shrinks. The module reuses what earlier calls
released, so it stays at the size that the largest call needed. To return that
memory to the system, drop the instance, or its worker.

### Limits

| Limit | Value | Beyond it |
| --- | --- | --- |
| input | 2,147,483,647 bytes, the most that one allocation can hold | `ResourceLimitError` |
| `maxOutputSamples` | 134,217,728 samples in all components by default; the facade's own bounds apply above it | `ResourceLimitError` |

The default admits an RGB image of 44 megapixels. It is lower than the native
default because the address space is 4 GiB. On generated 8-bit RGB images, the
module's memory, with the input in it, peaked at about 5 bytes for each output
sample in one tile, 479 MiB for 33 megapixels. In tiles of 1,024 by 1,024,
`decode` needed a quarter of that and `decodeRgba` a half. The result needs its
own memory outside the module as well. Set a lower limit for untrusted files on
small devices, and decode large images by `region` or with `reduce`.

## Left out

- Threads: a call uses one thread, and `maxThreads` is not an option. Several
  workers, each with its own instance, decode at the same time.
- WebAssembly SIMD: the scalar code of the native codec runs.
- Reading a source as needed, and cancelling a call. Terminating the worker
  stops one.
- Decoding into the caller's array, and the XML, UUID and other metadata boxes
  of a file.
- Encoding.
- JPX and Motion JPEG 2000 files, and JPIP. Raw codestreams that use extensions
  of Part 2 decode as they do natively, but this page makes no promise of them.

## Tests

`sh scripts/check-wasm.sh`, which the canonical gate and hosted CI run, builds
the package and tests it in Node with plain scripts. The project-authored
fixtures of the Python binding are its inputs.

- `tests/decode.mjs` compares every description, sample and refusal with the
  native facade's: the binding's own cases, every stream that the encoder's
  cases write under several requests, and truncated and altered copies. It works
  out canvas pixels from the native samples in exact arithmetic.
- `tests/interface.mjs` covers the forms of input and options, sizes beyond 32
  bits, every kind of refusal and who owns a result.
- `tests/memory.mjs` shows that memory does not grow over repeated calls. It
  leaves the module little memory and accepts only right samples or an error,
  and a build with the `fault-injection` feature panics to show what follows.
