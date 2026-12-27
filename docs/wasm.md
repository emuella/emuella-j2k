# WebAssembly package

Status: experimental and unpublished. `crates/emuella-j2k-wasm` builds a
WebAssembly module with its JavaScript and TypeScript declarations. No package
is published, no built module is in the repository, and the interface carries no
compatibility promise before the first release.

The package is an adapter over the [Rust facade](rust-api.md). It calls the
facade and adds no codec behaviour: admission, sample values, descriptions and
refusals are the facade's. It inspects, decodes and encodes raw J2K and HTJ2K
codestreams, and JP2 and JPH files, and it reads and writes [JPX
files](#jpx-files) and [Motion JPEG 2000 files](#motion-jpeg-2000-files).

## Build and load

```sh
sh scripts/build-wasm.sh OUTPUT
```

This needs the pinned Rust toolchain with its `wasm32-unknown-unknown` target,
and the `wasm-bindgen` command of the version that `Cargo.lock` holds. `OUTPUT`
gets the module, its JavaScript, its declarations, a `package.json` marked
private, and the licence files that must stay with the module. Use a fresh
directory. A local build can embed paths to the builder's Cargo registry.
Keep it private. Public distribution would require a separate proposal,
including a review of embedded paths, licences and runtime notices.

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

In Node 22 or later, give the module's bytes to `initSync`. For example,
set `APP` to a new directory outside the checkout. Build the private package
there and use both exports without a registry or a package manager.

```sh
sh scripts/build-wasm.sh "${APP:?Set APP to a new directory}/node_modules/emuella-j2k-wasm"
cd "$APP"
node --input-type=module <<'JS'
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Decoder, encode, initSync } from "emuella-j2k-wasm";

const url = import.meta.resolve("emuella-j2k-wasm/emuella_j2k_wasm_bg.wasm");
initSync({ module: readFileSync(new URL(url)) });
const data = Uint8Array.from({ length: 64 }, (_, i) => i);
const reader = new Decoder(encode({ width: 8, height: 8, data }));
try {
  assert.deepEqual(reader.decode().planes, [data]);
} finally {
  reader.free();
}
JS
```

Each call runs to its end on the thread that makes it, and a large image takes
seconds. Work in a worker to keep a page responsive.

The module is 5.0 MB, or 1.5 MB with gzip, and holds the whole codec. Its
JavaScript is 40 kB. Serve the module as `application/wasm`, so that a browser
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
| `iccProfiles(options)` | `read_file_icc_profiles` | the ICC profiles of a JP2 or JPH file, as below |
| `free()` | | releases the copy of the data |

`describe` answers component requests only. For a rendered request it throws
the facade's refusal, if any, and otherwise an `UnsupportedError` with feature
`"component_layout"`. In this package, read the rendered channels on the
decoded image. The separate [rendered description](jp2-presentation.md#discovering-rendered-channels)
available in Rust has no JavaScript binding.

A raw codestream that uses [extensions of Part 2](part2-signalling.md) decodes as
it does natively, with every option.

### ICC profiles

`iccProfiles` gives an array with one object for each ICC profile in the file's
Colour Specification boxes, and an empty one for a file without a profile:

| Property | Value |
| --- | --- |
| `specification` | the number of the box among the Colour Specification boxes, from 0, counting those without a profile. The colour of the file is that of box 0 |
| `method` | `"restricted_icc"` or `"any_icc"`, as the `color` of [a file](#files) has it |
| `profile` | its bytes as the file has them, in a `Uint8Array` of its own |

Nothing parses a profile, so one that is damaged is given too. A raw codestream
throws an `UnsupportedError`. A file whose boxes are damaged is refused before that,
by `new Decoder`.

`maxBoxes` and `maxBytes` in the options bound the boxes with a profile and the
bytes of their contents, and are 65,536 and 268,435,456 without them. Past either, a
`ResourceLimitError` is thrown. A `Decoder` holds its whole file, so there is no
reading on demand here.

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

Every integer in a result is a `number`, except the masks of a [JPX
file](#jpx-files), which are each a `bigint`. The codec's counts, sizes and
coordinates there are 32 bits or fewer, and places in the data are below 2^53, so
each is exact. Two that a JPX file can give are not when they are above 2^53 − 1:
the place of a fragment in another file, which is never read, and a time in
milliseconds. They are then the nearest `number`, as are the times, durations and
dates of a [Motion JPEG 2000 file](#motion-jpeg-2000-files) above that.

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

## JPX files

`new JpxFile(data, options)` takes a [JPX file](jpx.md), in the forms that a
`Decoder` takes, copies it and reads its boxes. `maxBoxes` and `maxBytes` of the
options are the facade's `JpxLimits`. A raw codestream, and a file without `jpx `
in its File Type box, throw an `UnsupportedError`.

```js
const file = new JpxFile(data);
try {
  for (const { rule, clause } of file.departures) {
    console.warn(`the file breaks ${clause}: ${rule}`);
  }
  const layer = file.decodeLayer(0); // as Decoder.decode gives an image
  for (const { image, duration } of file.compose()) {
    await show(image.planes, duration); // one picture at a time
  }
} finally {
  file.free();
}
```

A file can [break some rules](jpx.md#departures) and still be read. `departures`,
which `info` has as well, lists them: each has a `rule`, its `clause`, a `message`,
the `offset` of the first box that breaks it, and `doubt`. When `doubt` is a number,
the break leaves a picture in doubt, and the file gives descriptions but no
codestream, layer or picture. Look at the list before the samples: nothing else
says that a rule is broken.

`Decoder` also takes a JPX file that lists `jp2 `, as the JP2 file that it is. It
gives the first image, in `components` mode alone when the file has several
codestreams, and does not say which rules of JPX the file breaks. Choose `JpxFile`
to have the list and everything else in the file.

| Member | Facade operation | Result |
| --- | --- | --- |
| `departures` | `JpxFile::departures` | the rules that the file breaks |
| `info` | `read_jpx` | the brands, the requirements, the numbers of `codestreams` and of layers, the `composition`, the `extensions`, `presentationThreads`, `dataReferences` and `departures` |
| `codestream(index)` | `JpxFile::codestreams` and what applies to one | its `offset` and `length`, or `fragments`, and its `imageHeader`, `componentFormats`, `palette` and `componentMapping` |
| `layer(index)` | `JpxFile::layer_codestreams` and what applies to a layer | its `codestreams`, `colorSpecifications`, `channelDefinitions`, `opacity`, `registration`, `resolution` and `pixelFormats` |
| `instructions(set, options)` | `JpxInstructionSet::instruction` | instructions of a set of the composition, or with `extension` and `group` of an extension; from `start`, and at most `count` |
| `metadata()` | `JpxFile::metadata` | for each metadata box its `place`, the index of its `parent`, its `type` and `kind`, and its `text`, `numbers`, `id` or `data` |
| `entities(index, repetition)` | `JpxFile::entities` | what a number list stands for in a repetition of the extension that it is in |
| `readCodestream(index)` | `read_jpx_codestream` | the bytes of a codestream, for a `Decoder` |
| `decodeLayer(index, options)` | `decode_jpx_layer` | a layer, as `Decoder.decode` gives an image |
| `decodeLayerRgba(index, options)` | `decode_jpx_layer` | the same as [canvas pixels](#canvas-pixels) |
| `compose(thread, options)` | `compose_jpx_thread` | a `JpxFrames`, which iterates over the pictures |
| `free()` | | releases the copy of the data |

A property whose box is absent is `null`. Characters of a brand or a box type are
bytes, and the masks of the requirements are `bigint`. A file of a few bytes can
say that it has millions of layers, so `info` counts them, and `layer` describes
one.

`decodeLayer` takes `maxOutputSamples`, `anyIccProfile` and
`iccBlackPointCompensation`, as a [decoder](#options) does. A layer is always
rendered whole. `compose` takes them too, for each layer and picture, and
`maxFrameInstructions`, `maxFrameSamples` and `maxHeldSamples`, the facade's
`JpxFrameLimits`. Its thread is 0, the composition of the file, unless it is given
as another up to `info.presentationThreads`.

A `JpxFrames` renders each picture when it is asked for it. `next()` gives the
`image`, always of red, green, blue and opacity, the `duration` and the `start` in
milliseconds. A `duration` of `null` waits for the user, and a `start` of `null`
follows such a picture. `nextRgba()` gives the `image` as canvas pixels, and may
take turns with `next()`. A refusal ends the iteration. Each request reads the
boxes again within the same limits, which takes time in proportion to their number.

An iterator keeps the file's data, so it outlives `free()` of the `JpxFile`. It
holds the last picture and the layers that a later one uses again. It releases all
of this after the last picture or an error, or when a `for` loop is left early. If
you call `next()` yourself and stop before the end, call `return()` or `free()`.

### Writing one

`writeJpx(contents)` is the facade's `write_jpx`. It gives a `Uint8Array` with the
same bytes for the same contents, and decodes and codes nothing: codestreams go in
as they are. [Writing a file](jpx.md#writing-a-file) says what the facade fills in
and what it refuses.

```js
const slides = pictures.map((picture) => ({ data: encode(picture) }));
const file = writeJpx({
  codestreams: slides,
  defaultLayerHeader: { colorSpecifications: [{ method: "enumerated", space: 16 }] },
  composition: {
    width: 640,
    height: 480,
    repeats: null, // without end
    instructionSets: [{ tick: 1, instructions: slides.map(() => ({ life: 2000 })) }],
  },
});
```

| Property | Value |
| --- | --- |
| `codestreams` | required: `{data, pieces}` for each, where `pieces` has the length of each fragment, or is absent for a codestream in one |
| `defaultLayerHeader` | required, with `colorSpecifications`: what a layer has without its own. The other properties are those of `layer(index)` |
| `defaultCodestreamHeader` | what a codestream has without its own, as `codestream(index)` gives it. The facade makes an `imageHeader` and `componentFormats` that are absent |
| `codestreamHeaders`, `layerHeaders` | a header, or `{}`, for each codestream and layer, or an empty list |
| `codestreamGroups` | codestreams that are kept together after the others, as lists of `{data, pieces}` and of such lists |
| `pieceOrder` | `{codestream, piece}` for every piece, in the order in which they are to be in the file |
| `composition` | `width`, `height`, `repeats` and `instructionSets`, each with its `instructions`, `repeats` and `tick` |
| `extensions` | layer extensions: `repetitions`, `codestreamHeaders`, `groups` of `layerHeaders` and `instructionSets`, `start` and `frames` |
| `metadata` | boxes as `metadata()` lists them. Only a `kind` of `"contents"` needs its `type`, and `place` is the file's top level by default |
| `statedFeatures`, `vendorFeatures` | the standard features that only the caller knows of, and `{id, display}` for those of a vendor |
| `baseline` | `true` for a file that every baseline reader shows |

The [rules for options](#options) hold for these objects, with one exception: a
`repeats` or a `life` of `null` is what it is in reading, without end and until the
user goes on. Leave the property out for its default, 0. An instruction persists
unless `persist` is `false`.

What reading gives can be written again: `codestream(index)`, `layer(index)`, a
set with its `instructions(set)` in place of their number, and the metadata. The
`offset`, `length` and `fragments` of a codestream and the `codestreams` of a layer
tell of the file that was read, and are not used. A set whose `reserved` is not
`null` is refused, since an instruction set that the standard reserves cannot be
written. Any name that reading does not give there is refused as unknown. A colour
without a `precedence` has 0, and one without an `approximation` has 1, which says
that it is exact.

## Motion JPEG 2000 files

`new Mj2Movie(data)` takes a [Motion JPEG 2000 file](motion-jpeg-2000.md), in the
forms that a `Decoder` takes, copies it and reads the boxes that describe it.

```js
const movie = new Mj2Movie(data);
try {
  const video = movie.info.tracks.find(({ media }) => media.kind === "video");
  const shown = movie.sampleAt(video.id, 12_500, 1000); // after 12.5 seconds
  if (shown) {
    const { width, height, data } = movie.decodeRgba(video.id, shown.sample.index);
    context.putImageData(new ImageData(data, width, height), 0, 0);
  }
} finally {
  movie.free();
}
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `info` | `Mj2Movie::read` | the brands, `timescale`, `duration`, dates, `rate`, `volume` and `matrix`, and the `tracks` |
| `track(id)` | `Mj2Movie::track` | one of the tracks: its `edits`, `timescale`, `sampleCount` and `media`, with the `descriptions` of its samples, and the rest that a track has |
| `sample(track, index)` | `Mj2Track::sample` | the `offset` and `length` of a sample in the file, its `description`, `duration`, `decodeTime` and `compositionTime` |
| `sampleData(track, first, count)` | `Mj2Track::samples_from` | the bytes of `count` samples from `first` on, one after another, or of that one without a `count` |
| `sampleAt(track, time, timescale)` | `Mj2Track::sample_at` | the `sample` that the movie shows at `time / timescale` seconds, with the `edit` and the `mediaTime` that lead to it, or `null` where the track shows nothing |
| `decode(track, index, options)` | `Mj2Track::frame` and `Mj2Frame::decode_partial`, `decode` or `decode_rendered_partial` | a frame, as `Decoder.decode` gives an image |
| `decodeRgba(track, index, options)` | the same | the frame as [canvas pixels](#canvas-pixels) |
| `free()` | | releases the copy of the file |

A track is named by its `id`, and a sample by its place from 0. The names and the
units are those of the [command line](command-line.md#what-info---mj2-tells) in
camel case, except that a description has the bytes of its `jp2Header` and
`prefix` and not their number.

A sample of audio is one value of each channel, so take many of them in one call.
`sampleData` gives them as they are in the file. The bytes of a frame are the box,
or two boxes for two fields, with its codestream in it, so give a frame to
`decode` and not its bytes to a `Decoder`. Samples of a file may share their
bytes, so `sampleData` refuses to give more bytes than the whole file has.

`decode` and `decodeRgba` take the [options of a decoder](#options), and
`picture`: `"frame"`, the default, or one field of a frame that has two, as
`"first_field"`, `"second_field"`, `"top_field"` or `"bottom_field"`.

Every call reads the boxes of the file again, and no other frame than the one it
is for. For a film of 500,000 frames that took some 10 milliseconds in Node.

### Writing a movie

`Mj2Writer` is the facade's writer. It gives the file in parts, so that no more
than one frame is in memory:

```js
const writer = new Mj2Writer({ timescale: 25 });
try {
  const video = writer.addVideoTrack({ timescale: 25, color: "srgb" });
  for await (const image of pictures) {
    await output.write(writer.encodeFrame(video, image, 1, options));
  }
  await output.write(writer.finish());
} finally {
  writer.free();
}
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `new Mj2Writer(options)` | `Mj2Writer::new` | a writer, with `timescale`, `creationTime`, `matrix` and `volume` of the movie |
| `addVideoTrack(options)` | `add_video_track_owned` | the number of the new track |
| `addAudioTrack(options)` | `add_audio_track` | the same |
| `writeFrame(track, codestreams, duration)` | `write_frame` | bytes of the file, with a frame of the codestreams in an `Array`: one, or its two fields |
| `encodeFrame(track, image, duration, options)` | `encode_frame` | bytes of the file, with the image [encoded](#encoding) as `encode` does |
| `writeAudio(track, data)` | `write_audio` | bytes of the file, with audio samples as they are |
| `setEdits(track, edits)` | `set_edits` | nothing: the edits go into the last part |
| `finish()` | `finish` | the last bytes of the file |
| `free()` | | releases the writer |

Put the parts one after another in the order of the calls. The file cannot be
read before the bytes of `finish()` are in it, and the writer gives nothing after
them. The first part has the beginning of the file as well.

| Property of a video track | Default | Meaning |
| --- | --- | --- |
| `timescale` | required | the units of a second in the durations of its frames |
| `color`, `palette`, `channels`, `captureResolution`, `displayResolution` | as for a [file](#files) | what the channels of every frame are |
| `fields` | `"whole"` | whether a frame is two fields, and which is first: `"top_first"`, `"bottom_first"` or `"unknown_order"` |
| `originalFormat` | none | how the picture was taken: `"whole"`, `"top_earlier"`, `"top_later"` or `"unknown_order"` |
| `displaySize`, `matrix`, `layer`, `graphicsMode`, `opcolor`, `pixelAspectRatio`, `cleanAperture` | the frame as it is | how to show it |

| Property of an audio track | Default | Meaning |
| --- | --- | --- |
| `encoding` | required | `"twos_complement"`, with the most significant byte first, or `"offset_binary"` |
| `channels`, `bitsPerSample`, `sampleRate` | required | the last in samples a second |
| `volume`, `balance` | `256`, `0` | in units of 1/256 |

Both have `enabled`, `inMovie`, `alternateGroup` and `language` as well. An edit is
a `duration` in units of the movie, a `content` of `"empty"`, `"media"` or
`"dwell"`, and for the last two a `time` in units of the track. The [rules for
options](#options) hold for all of these, and [the
facade's](motion-jpeg-2000.md#writing) for the file.

A call that is refused gives and changes nothing, and the writer goes on. There is
one exception: when the browser has no memory for a part, the part is lost and the
file with it, so the writer refuses every later call.

### Movies and memory

A browser limits reading much more than writing:

- An `Mj2Movie` has a copy of the whole file in the module. A file of more than
  2,147,483,647 bytes is refused, and the browser must have memory for that copy
  beside the caller's own until the caller lets go of it. The module's 4 GiB also
  has to hold the frame that is decoded. A small device allows far less. To show
  a longer film, make files of its parts.
- An `Mj2Writer` holds where each frame and run of audio is, some 35 bytes of the
  module's memory for each, and never the frames. The film can thus be far larger
  than the module's memory, and than what `Mj2Movie` can read: a test writes 256
  MiB and the module does not grow. The parts are the caller's. Write each to a
  file, such as a `FileSystemWritableFileStream`, or send it away before the next;
  a `Blob` of all of them takes what the browser has for one.
- One frame needs what [one image](#limits) of its size needs, and memory is used
  again for the next.

## Encoding

| Function | Facade operation | Result |
| --- | --- | --- |
| `encode(image, options)` | `encode_general_with` | a raw codestream |
| `encodeFile(image, file, options)` | `encode_general_file` | a JP2 or JPH file |
| `derivedStepForSize(size, bitsPerSample, decompositionLevels)` | `GeneralEncodeStep::derived_for_size` | the [step of a size](#a-step-by-its-size), as `{exponent, mantissa}` |
| `subBandGains(decomposition)` | `GeneralEncodeDecomposition::sub_band_gains` | an array of the [gain](#extensions-of-part-2) of every sub-band |
| `componentDepths(image, options)` | `general_encode_component_depths` | an array of the precision of every component of the codestream |
| `decorrelation(image, components, kept, options)` | `general_encode_decorrelation` | `array`, `offsets` and `variances` for a component stage |
| `encodeRequirements(image, options)` | `general_encode_requirements` | `componentSamples`, `codeBlocks` and `workingBytes`, with every check that comes before the samples |
| `wrapCodestream(codestream, file)` | `wrap_codestream` | a file that holds the codestream's bytes unchanged |
| `writeJpx(contents)` | `write_jpx` | a [JPX file](#writing-one) of codestreams, layers and pictures that they make |
| `new Mj2Writer(options)` | `Mj2Writer` | a [Motion JPEG 2000 file](#writing-a-movie), a frame at a time |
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
| `quantization` | `"reversible"` | `"reversible"`; one `{exponent, mantissa}` from which the others derive, as `derivedStepForSize` gives it [by its size](#a-step-by-its-size); or an array of them for LL, then HL, LH and HH of each level from the coarsest |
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
| `part2` | none | [extensions of Part 2](#extensions-of-part-2), for a raw codestream |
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

### A step by its size

`derivedStepForSize(size, bitsPerSample, decompositionLevels)` gives the
`quantization` of a size in sample values. The size is that of the finest level,
before the gain of the sub-bands there, and each coarser level has half the size of
the one before. Without decomposition it is that of LL. The step that is given, and
written, is that of LL, the nearest there is: `derivedStepForSize(0.5, 8, 5)` is
`{exponent: 13, mantissa: 0}`. `bitsPerSample` is the precision of the component,
or with extensions of Part 2 what `componentDepths` gives. A size that no exponent
reaches, or that is not above zero, throws an `InvalidArgumentError`.

### Extensions of Part 2

`part2` uses the extensions of ISO/IEC 15444-2 that the codec [can
write](part2-encoding.md), whose page says what each does and which combinations
are refused. Many readers do not know them. `encode` writes them, and
`writeJpx` puts such a codestream into a file. `encodeFile` and an `Mj2Writer`
refuse them. An empty `part2` is none.

```js
// Three components, in a codestream of two.
const { array, offsets } = decorrelation(image, [0, 1, 2], 2);
const codestream = encode(image, {
  quantization: { exponent: 14, mantissa: 0 },
  part2: {
    componentStages: [[{ inputs: [0, 1], outputs: [0, 1, 2], array, offsets }]],
  },
});
```

| Property | Meaning |
| --- | --- |
| `bypassStart` | 2, 3 or 4: the bit-plane from which the style `"bypass"` writes raw bits, in place of the fifth |
| `dcOffsets` | `{kind, values}` with an offset for each component, in place of the level shift |
| `components` | an object as below for each component of the image, or an empty array |
| `componentStages` | an array of stages, in the order in which a decoder runs them. Each is an array of `{inputs, outputs, array, offsets}`: the numbers of the components that go in and come out, the weights row by row, and what is added to each output |

An object in `components` has any of:

| Property | Meaning |
| --- | --- |
| `pointTransform` | `"sign_magnitude"`; `{kind: "gamma", exponent, toeSlope, threshold, continuityA, continuityB, codedBits}`; or `{kind: "table", precision, values, codedBits, codedSigned, minimum, maximum}`, of which the last three may be left out |
| `deadzone` | an adjustment for every sub-band, or an array with one for each |
| `trellis` | whether to use trellis coded quantisation |
| `decomposition` | `{splits, depths, structure}`, where a split is `"none"`, `"both"`, `"horizontal"` or `"vertical"`, and the last two may be left out |
| `kernel` | `{kind: "reversible", steps, startsOdd}` with `{exponent, residue, coefficients}` for each step, or `{kind: "irreversible", steps, scale, startsOdd}` with an array of coefficients for each step |

The kind of numbers is the type in which the codestream has them:
`"unsigned_8"`, `"signed_16"`, `"signed_32"`, `"float_32"` or `"float_64"`.
Offsets of components have no `"signed_32"`, and arrays no `"unsigned_8"`. Whole
kinds take a `bigint` too, and the others only a `number`, which `"float_32"`
rounds to the nearest that it holds.

`subBandGains` has an entry for each sub-band in the order of an array of
`quantization` or `deadzone`: the base-2 logarithm of its gain. `componentDepths`
tells what the exponents of steps go by where a point transform or a stage
changes the depth. `decorrelation` finds a stage for the image itself that joins
`components` and keeps `kept` of what it makes of them.

### Files

| Property | Default | Meaning |
| --- | --- | --- |
| `color` | required | `"grayscale"`, `"srgb"`, `"sycc"`, `"unspecified"`, or `{kind, profile}` with an ICC profile, where `kind` is `"restricted_icc"` or `"any_icc"`; in a JPH file also [code points](colour-code-points.md), as `{kind: "parameterized", primaries, transfer, matrix, fullRange}` |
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
| `ResourceLimitError` | a limit would be exceeded, or the module or the browser has no memory for the work, the data or the result; `allocationFailed` is `true` for memory and `false` for a limit |
| `InternalError` | the module stopped, or a defect in this package |

Choose by `name`, `feature` and `allocationFailed`, not by the message. An exception that the
caller's own object throws while it is read passes through unchanged. Calling a
decoder after `free()` throws a plain `Error`, but do not rely on it: after
some 8,000 such calls the instance refuses every call. A getter among the
options may use the package, but must not free the decoder whose call reads it.

If an image fails with an `allocationFailed` of `true`, decode less of it at a
time, or encode it in tiles. A size that overflows the module's 32-bit
arithmetic is an `InvalidInputError`, as damaged input is.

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

The module has its own memory, of at most 4 GiB. Only a `Decoder`, a `JpxFile`, a
`JpxFrames`, an `Mj2Movie` and an `Mj2Writer` hold any of it between calls: the
copy of the data, what inspection found, what the [next picture](#jpx-files)
needs, and [where the frames are](#movies-and-memory). `free()` releases that, as
`using` does where the engine has it. Otherwise the garbage collector does at some
later time, so call `free()` for large inputs.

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
| `maxOutputBytes`, to encode | 2,147,483,647 bytes by default | `ResourceLimitError`, before any comment is copied into the codestream if the comments alone need more. The package copies them into the module first |
| `maxOutputSamples`, to decode | 134,217,728 samples in all components by default; the facade's own bounds apply above it | `ResourceLimitError` |
| the codestreams or audio of one call of an `Mj2Writer` | 2,147,483,647 bytes | `ResourceLimitError` |
| all lists of the contents of a JPX file to write, in one another too | 1,048,576 entries together, each counted as often as something names it, and 32 groups of codestreams in one another | `InvalidArgumentError` |
| all lists of `part2`, in one another too | 4,194,304 entries together, where each component, stage and collection counts as 16 | `InvalidArgumentError` |
| `maxBoxes` and `maxBytes` of a JPX file | 65,536 boxes, and 268,435,456 bytes copied or joined from them, by default | `ResourceLimitError` |
| `maxFrameInstructions`, `maxFrameSamples` and `maxHeldSamples` of `compose` | 65,536 instructions, 1,073,741,824 samples of work and 268,435,456 samples held, for a picture, by default | `ResourceLimitError` |

The default of `maxOutputSamples` admits an RGB image of 44 megapixels. It is
lower than the native default because the address space is 4 GiB. On generated
8-bit RGB images, the module's memory, with the input in it, peaked at about 5
bytes for each output sample in one tile, 479 MiB for 33 megapixels. In tiles of
1,024 by 1,024, `decode` needed a quarter of that and `decodeRgba` a half. The
result needs its own memory outside the module as well. Set a lower limit for
untrusted files on small devices, and decode large images by `region` or with
`reduce`.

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
  boxes of a JP2 or JPH file. `JpxFile.metadata()` has those of a JPX file.
- Reading the [code points](colour-code-points.md) of a JPH file's colour as
  values. Such a file is still rendered.
- Iterators over the samples and frames of a Motion JPEG 2000 file, which are
  found by their numbers in any order, and decoding of its audio.
- JPIP.

## Tests

`sh scripts/check-wasm.sh`, which the canonical gate and hosted CI run, builds
the package and tests it in Node with plain scripts. The project-authored
fixtures of the Python binding are its inputs.

- `tests/decode.mjs` compares every description, sample and refusal with the
  native facade's: the binding's own cases, every stream that the encoder's
  cases write under several requests, and truncated and altered copies. It works
  out canvas pixels from the native samples in exact arithmetic.
- `tests/jpx.mjs` compares the description, codestreams, layers, pictures,
  broken rules and refusals of JPX files with the native facade's, on the
  fixtures that the Python binding uses, on truncated and altered copies of them,
  and on files that say that they hold far more than they do. It also covers who
  owns a file and its pictures.
- `tests/jpx_write.mjs` compares written JPX files with those of the native facade,
  writes again what is read of one, and covers codestreams in pieces and groups,
  animation, every refusal of this package and who owns the contents.
- `tests/mj2.mjs` compares the description, samples, times, frames, fields and
  refusals of Motion JPEG 2000 files with the native facade's, on files of every
  kind of track, on truncated and altered copies of them, and on files that say
  that they hold far more than they do. It also covers who owns a file.
- `tests/mj2_write.mjs` compares every byte of written files with the native
  facade's, and covers refused calls, after which the writer goes on, every
  refusal of this package and who owns what a call gives and takes.
- `tests/encode.mjs` compares encoded bytes, refusals and requirements with the
  native facade's, on the binding's own cases and on more regions of interest. It
  also covers the forms of images and options, and sizes beyond 32 bits.
- `tests/part2.mjs` compares codestreams with extensions of Part 2, and refusals,
  with the native facade's, reads them back alone and from a JPX file, and covers
  what may be asked before encoding and every refusal of this package.
- `tests/interface.mjs` covers the forms of input and options of the decoder,
  sizes beyond 32 bits, every kind of refusal and who owns a result.
- `tests/declarations.mjs` checks the private flag, package identity,
  export map, directory contents and exact licence and notice files.
  It compares the named exports and checks option properties. A small
  round trip checks the generated declarations
  and the lifetime of the result after `free()` even without a compiler.
  The test rejects a rename in both files and a required decode argument.
  Where the machine has `tsc` or Deno, or `EMUELLA_TSC` names a compiler,
  the compiler checks `tests/types.mjs` and the example. Otherwise the test
  reports that it skipped this part. To require compilation, run
  `EMUELLA_TSC=deno sh scripts/check-wasm.sh` with Deno installed, or
  set `EMUELLA_TSC` to `tsc` with TypeScript installed.
- `tests/example.mjs` runs the example's worker and server in Node.
- `tests/memory.mjs` shows that memory does not grow over repeated calls, nor
  with the length of a movie that is written. It leaves the module little
  memory and accepts only a right result or an error, and a build with the
  `fault-injection` feature panics to show what follows.

No test here runs a browser. The example was tried by hand in headless
Chromium 151: it encoded a picture with opacity to JP2 and JPH, with and
without loss, showed the files, reported a damaged one, and went on after a
cancelled call. No other browser was tried. Encoding with
`part2` was not tried in one, nor was reading or writing JPX and Motion JPEG 2000
files.
