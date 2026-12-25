// The package's encodes are the native facade's, byte for byte, and so are its
// refusals and what it says that an encode needs. The cases are those of the
// Python binding, whose arguments become this package's options here.

import assert from "node:assert/strict";
import { runInNewContext } from "node:vm";

import {
  answers,
  assertThrows,
  fileOptions,
  fixture,
  load,
  named,
  optionNames,
  run,
  thrown,
  value,
  withDecoder,
} from "./support.mjs";

const codec = await load();
const cases = answers("encode.json").cases;
const { large, regions } = answers("wasm.json");

/**
 * Assert that the module needs what the native facade does, or a little less:
 * the lists among its working storage hold pointers of half the size.
 */
function assertWorkingBytes(actual, native, name) {
  assert.ok(actual <= native && actual > native * 0.99, `${name}: ${actual} for ${native}`);
}

const invalid = (call) => assertThrows(call, "InvalidArgumentError");

const size = ([width, height]) => ({ width, height });
const range = ([first, end]) => ({ first, end });

/** The typed array of the numbers in an array of the `struct` module's format. */
function typedArray({ samples, format }) {
  const bytes = fixture(samples.file);
  const code = format.at(-1);
  const [Kind, itemSize, read] = {
    "?": [Uint8Array, 1, "getUint8"],
    B: [Uint8Array, 1, "getUint8"],
    b: [Int8Array, 1, "getInt8"],
    H: [Uint16Array, 2, "getUint16"],
    h: [Int16Array, 2, "getInt16"],
    I: [Uint32Array, 4, "getUint32"],
    i: [Int32Array, 4, "getInt32"],
    Q: [Uint32Array, 8, "getBigUint64"],
    q: [Int32Array, 8, "getBigInt64"],
  }[code];
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const little = !format.startsWith(">");
  return Kind.from({ length: bytes.length / itemSize }, (_, index) =>
    Number(view[read](index * itemSize, little)),
  );
}

/** The bits of an item of the `struct` format, where it implies a precision. */
const implied = ({ format }) => (format === "?" ? 1 : undefined);

function quantization(given) {
  if (given?.size) {
    const { size, bits_per_sample: bits, decomposition_levels: levels } = given;
    return codec.derivedStepForSize(size, bits, levels);
  }
  return Array.isArray(given)
    ? Array.isArray(given[0])
      ? given.map(([exponent, mantissa]) => ({ exponent, mantissa }))
      : { exponent: given[0], mantissa: given[1] }
    : given;
}

function coding(given) {
  const { code_block_size: block, precincts, ...rest } = given ?? {};
  return {
    ...named(rest),
    codeBlockSize: block && size(block),
    precincts: precincts?.length === 1 ? size(precincts[0]) : precincts?.map(size),
  };
}

const volume = ({ resolutions, components, ...rest }) => ({
  ...named(rest),
  resolutions: resolutions && range(resolutions),
  components: components && range(components),
});

/** A rectangle, or a mask of the component's shape. */
const interest = (given) =>
  Array.isArray(given)
    ? { x: given[0], y: given[1], ...size(given.slice(2)) }
    : { mask: typedArray(given) };

function image(given, call) {
  const { origin, precision, size: area, layout } = call ?? {};
  const common = { origin: origin && { x: origin[0], y: origin[1] }, precision };
  const describe = (item) => {
    if (item.component === undefined) {
      return { samples: typedArray(item), precision: precision ?? implied(item) };
    }
    const { component, separation, coding: own, region, ...rest } = item;
    const { precision: bits, quantization: steps, guard_bits: guardBits, ...unknown } = rest;
    assert.deepEqual(unknown, {}, "a component's property that is not carried over");
    return {
      samples: typedArray(component),
      precision: bits,
      separation: separation && { horizontal: separation[0], vertical: separation[1] },
      quantization: quantization(steps),
      guardBits,
      coding: own && coding(own),
      region: region && interest(region),
    };
  };
  if (Array.isArray(given) || given.component !== undefined) {
    const list = Array.isArray(given) ? given : [given];
    const [height, width] = (list[0].component ?? list[0]).shape;
    return {
      ...common,
      ...(area ? size(area) : { width, height }),
      components: list.map(describe),
    };
  }
  const { shape } = given;
  const planar = layout === "CHW";
  const [height, width] = planar ? shape.slice(1) : shape;
  return {
    ...common,
    precision: precision ?? implied(given),
    width,
    height,
    data: typedArray(given),
    layout: planar ? "planar" : undefined,
  };
}

function options(given) {
  const {
    coding: own,
    quantization: steps,
    tile_size: tile,
    tile_origin: origin,
    progression_volumes: volumes,
    tile_progressions: tiles,
    comments,
    layers,
    profile,
    max_threads: _,
    ...rest
  } = given ?? {};
  return {
    ...named(rest),
    coding: own && coding(own),
    quantization: quantization(steps),
    tileSize: tile && size(tile),
    tileOrigin: origin && { x: origin[0], y: origin[1] },
    progressionVolumes: volumes?.map(volume),
    tileProgressions: tiles?.map(([tile, list]) => ({ tile, volumes: list.map(volume) })),
    comments: comments?.map(value),
    layers: layers && { kind: layers[0], values: layers[1] },
    profile: profile && cinema(profile),
  };
}

const cinema = ([name, [frames, seconds]]) => ({ name, frameRate: { frames, seconds } });

function encoded(given) {
  if (given.codestream) {
    return codec.wrapCodestream(value(given.codestream), fileOptions(given.file));
  }
  const picture = image(given.image, given.call);
  return given.file
    ? codec.encodeFile(picture, fileOptions(given.file), options(given.encoder))
    : codec.encode(picture, options(given.encoder));
}

const grey = { width: 4, height: 2, data: Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8) };
const jp2 = { color: "grayscale" };

await run({
  "every native encode has the same bytes here, and every refusal the same words"() {
    const counts = { bytes: 0, refusals: 0 };
    for (const given of cases) {
      const { result, name } = given;
      if (given.encoder?.max_threads === 0) {
        // The package has no such option.
        continue;
      }
      if (result.file) {
        const bytes = encoded(given);
        assert.ok(bytes.constructor === Uint8Array, name);
        assert.ok(Buffer.from(bytes).equals(fixture(result.file)), name);
        counts.bytes += 1;
      } else {
        const { exception, feature, message, attributes } = result.error;
        const error = assertThrows(() => encoded(given), exception, feature ?? undefined);
        const needs = /(?<=^limit `max_working_bytes` .* needs )\d+/;
        const [actual, native] = [error.message, message].map((words) => words.match(needs)?.[0]);
        if (native) {
          assertWorkingBytes(Number(actual), Number(native), name);
        }
        assert.equal(error.message.replace(needs, ""), message.replace(needs, ""), name);
        const limit = exception === "ResourceLimitError" ? { allocationFailed: false } : {};
        assert.deepEqual({ ...error }, { name: exception, ...limit, ...attributes }, name);
        counts.refusals += 1;
      }
    }
    assert.ok(counts.bytes > 60 && counts.refusals > 25, JSON.stringify(counts));
    console.log(`     ${counts.bytes} encodes and ${counts.refusals} refusals`);
  },

  "what an encode needs is what the native facade says"() {
    let refusals = 0;
    for (const given of cases.filter(({ requirements }) => requirements)) {
      const call = () =>
        codec.encodeRequirements(image(given.image, given.call), options(given.encoder));
      const { error, working_bytes: workingBytes, ...native } = given.requirements;
      if (error) {
        assert.equal(assertThrows(call, error.exception).message, error.message, given.name);
        refusals += 1;
      } else {
        const needs = call();
        assertWorkingBytes(needs.workingBytes, workingBytes, given.name);
        const expected = { workingBytes: needs.workingBytes, ...named(native) };
        assert.deepEqual(needs, expected, given.name);
      }
    }
    assert.ok(refusals > 0);
  },

  "a profile's limits are the native facade's"() {
    let profiles = 0;
    for (const { encoder, profile_bytes: limits } of cases) {
      if (encoder?.profile) {
        const [maxFrameBytes, maxComponentBytes] = limits;
        assert.deepEqual(codec.profileLimits(cinema(encoder.profile)), {
          maxFrameBytes,
          maxComponentBytes,
        });
        profiles += 1;
      }
    }
    assert.ok(profiles > 3);
    const slow = { name: "cinema_2k", frameRate: { frames: 1, seconds: 2 ** 32 - 1 } };
    assert.deepEqual(codec.profileLimits(slow), { maxFrameBytes: null, maxComponentBytes: null });
  },

  "a step is given by its size"() {
    assert.deepEqual(codec.derivedStepForSize(0.5, 8, 5), { exponent: 13, mantissa: 0 });
    assert.deepEqual(codec.derivedStepForSize(0.75, 8n, 0), { exponent: 9, mantissa: 1024 });
    for (const size of [0, -1, NaN, Infinity, 1e-9, 1e9]) {
      const error = assertThrows(() => codec.derivedStepForSize(size, 8, 5), "InvalidArgumentError");
      assert.match(error.message, /`size` .*: no exponent of 0 to 31/);
    }
    for (const [size, bits, levels, message] of [
      ["0.5", 8, 5, /size/],
      [0.5, 256, 5, /bitsPerSample/],
      [0.5, -1, 5, /bitsPerSample/],
      [0.5, 8, 1.5, /decompositionLevels/],
      [0.5, 8, undefined, /decompositionLevels/],
    ]) {
      const call = () => codec.derivedStepForSize(size, bits, levels);
      assert.match(assertThrows(call, "InvalidArgumentError").message, message);
    }
  },

  "a file gives the profile it was written with"() {
    const files = cases.filter(({ file, result }) => Array.isArray(file?.color) && result.file);
    assert.ok(files.length > 1);
    for (const { file, result, name } of files) {
      withDecoder(codec, fixture(result.file), (decoder) => {
        const [method, profile] = file.color;
        const expected = [{ specification: 0, method, profile: value(profile) }];
        assert.deepEqual(decoder.iccProfiles(), expected, name);
        const bytes = expected[0].profile.length;
        assert.deepEqual(decoder.iccProfiles({ maxBoxes: 1, maxBytes: bytes + 3 }), expected);
        for (const limits of [{ maxBoxes: 0 }, { maxBytes: bytes + 2 }]) {
          assertThrows(() => decoder.iccProfiles(limits), "ResourceLimitError");
        }
        assert.throws(() => decoder.iccProfiles({ maxBox: 1 }));
      });
    }
    withDecoder(codec, codec.encodeFile(grey, jp2), (decoder) =>
      assert.deepEqual(decoder.iccProfiles(), []),
    );
    withDecoder(codec, codec.encode(grey), (decoder) =>
      assertThrows(() => decoder.iccProfiles(), "UnsupportedError", "input_format"),
    );
    // A second box, whose profile is not one.
    const bytes = Buffer.from(codec.encodeFile(grey, jp2));
    const start = bytes.indexOf("jp2h") - 4;
    const end = start + bytes.readUInt32BE(start);
    bytes.writeUInt32BE(end - start + 13, start);
    const added = Buffer.from("0000000d636f6c720300000908", "hex");
    const file = Buffer.concat([bytes.subarray(0, end), added, bytes.subarray(end)]);
    withDecoder(codec, file, (decoder) =>
      assert.deepEqual(decoder.iccProfiles(), [
        { specification: 1, method: "any_icc", profile: Uint8Array.of(9, 8) },
      ]),
    );
    // The same box, longer than the one that holds it.
    file.writeUInt32BE(14, end);
    assertThrows(() => new codec.Decoder(file), "InvalidInputError");
  },

  "regions of interest give the native bytes and refusals"() {
    const { width, height, samples, cases } = regions;
    const planes = [0, 1, 2].map((index) =>
      fixture(samples).slice(index * width * height, (index + 1) * width * height),
    );
    for (const { name, region, blockCoder, htPasses, answer } of cases) {
      const chosen = region.mask ? { mask: fixture(region.mask) } : region;
      const call = () =>
        codec.encode(
          {
            width,
            height,
            components: planes.map((samples) => ({ samples, region: chosen })),
          },
          {
            componentTransform: true,
            coding: { blockCoder, htPasses },
            layers: { kind: "bytes", values: [2500, null] },
          },
        );
      if (answer.error) {
        assert.equal(assertThrows(call, answer.error).message, answer.message, name);
      } else {
        assert.ok(Buffer.from(call()).equals(fixture(answer.file)), name);
      }
    }
  },

  "a decoded image encodes to the file it came from"() {
    for (const [index, { file }] of large.entries()) {
      const { width, height, planes } = withDecoder(codec, fixture(file), (decoder) =>
        decoder.decode(),
      );
      const interleaved = new Uint8Array(width * height * 3);
      planes.forEach((plane, component) =>
        plane.forEach((sample, place) => {
          interleaved[place * 3 + component] = sample;
        }),
      );
      const format = ["jp2", "jph"][index];
      const how = {
        componentTransform: true,
        coding: { blockCoder: ["classic", "high_throughput"][index] },
      };
      for (const picture of [
        { width, height, components: planes },
        { width, height, data: interleaved },
      ]) {
        const bytes = codec.encodeFile(picture, { format, color: "srgb" }, how);
        assert.ok(Buffer.from(bytes).equals(fixture(file)), file);
      }
    }
  },

  "samples come from any typed array of integers of up to 32 bits"() {
    const expected = codec.encode(grey);
    const padded = new Uint8Array(16);
    padded.set(grey.data, 3);
    const shared = new Uint8Array(new SharedArrayBuffer(8));
    shared.set(grey.data);
    for (const data of [
      new Uint8ClampedArray(grey.data),
      padded.subarray(3, 11),
      shared,
      Buffer.from(grey.data),
      runInNewContext("bytes => Uint8Array.from(bytes)")(grey.data),
    ]) {
      assert.deepEqual(codec.encode({ ...grey, data }), expected);
      assert.deepEqual(codec.encode({ width: 4, height: 2, components: [data] }), expected);
    }
    // An `ImageData` has its properties on its prototype.
    const imageData = Object.create({
      width: 1,
      height: 2,
      data: new Uint8ClampedArray(grey.data),
      colorSpace: "srgb",
    });
    assert.deepEqual(
      codec.encode(imageData),
      codec.encode({ width: 1, height: 2, data: grey.data }),
    );
    for (const data of [
      new BigInt64Array(8),
      new Float32Array(8),
      new DataView(new ArrayBuffer(8)),
      new ArrayBuffer(8),
      [1, 2, 3, 4, 5, 6, 7, 8],
      "12345678",
      8,
    ]) {
      invalid(() => codec.encode({ ...grey, data }));
      invalid(() => codec.encode({ width: 4, height: 2, components: [{ samples: data }] }));
    }
  },

  "an array of another length than the image is refused"() {
    const component = (samples, more) => ({ width: 4, height: 2, components: [{ samples, ...more }] });
    for (const picture of [
      { ...grey, data: new Uint8Array(0) },
      { ...grey, data: new Uint8Array(7) },
      { ...grey, data: new Uint8Array(9) },
      { ...grey, width: 2 ** 32 - 1, height: 2 ** 32 - 1 },
      { ...grey, width: 2 ** 31, height: 2 },
      component(new Uint8Array(7)),
      component(new Uint8Array(16)),
      component(new Uint8Array(8), { separation: { horizontal: 2, vertical: 1 } }),
      component(new Uint8Array(8), { region: { mask: new Uint8Array(7) } }),
      component(new Uint8Array(8), { region: { mask: new Uint16Array(8) } }),
      { ...grey, width: 0 },
      { width: 0, height: 2 ** 32 - 1, components: [new Uint32Array(1)], precision: 8 },
      { width: 1, height: 1, data: new Uint8Array(16385) },
      { width: 1, height: 1, components: Array(16385).fill(new Uint8Array(1)) },
    ]) {
      invalid(() => codec.encode(picture));
      invalid(() => codec.encodeRequirements(picture));
    }
    const detached = new Uint8Array(8);
    structuredClone(detached.buffer, { transfer: [detached.buffer] });
    invalid(() => codec.encode({ ...grey, data: detached }));
  },

  "samples that a 32-bit module cannot hold are refused, not cut"() {
    // The second length would be that of the image as 32 bits.
    class Vast extends Uint8Array {
      get byteLength() {
        return 2 ** 32 + super.byteLength;
      }
    }
    const vast = { width: 2 ** 16, height: 2 ** 15, data: new Uint8Array(2 ** 31) };
    for (const picture of [vast, { ...grey, data: Vast.from(grey.data) }]) {
      assertThrows(() => codec.encode(picture), "ResourceLimitError");
    }
  },

  "an array that says another length than it has is refused, not read past"() {
    class Liar extends Uint8Array {
      calls = 0;
      get byteLength() {
        this.calls += 1;
        return this.calls === 1 ? 8 : 4;
      }
    }
    invalid(() => codec.encode({ ...grey, data: new Liar(4) }));
    // The precision's bytes, too, are of the items that the array has.
    const names = Object.defineProperty(new Uint8Array(8), Symbol.toStringTag, {
      value: "Uint32Array",
    });
    invalid(() => codec.encode({ ...grey, data: names, precision: 8 }));
  },

  "an image has either data or components"() {
    for (const picture of [
      undefined,
      null,
      5,
      [grey],
      { width: 4, height: 2 },
      { ...grey, components: [grey.data] },
      { width: 4, height: 2, components: [grey.data], layout: "planar" },
      { width: 4, height: 2, components: grey.data },
      { width: 4, height: 2, components: [] },
      { ...grey, layout: "HWC" },
      { ...grey, width: undefined },
      { ...grey, width: 4.5 },
      { ...grey, width: 2 ** 32 + 4 },
      { ...grey, precision: 9 },
      { ...grey, precision: 256 + 8 },
      { ...grey, colorSpace: "srgb" },
      { width: 4, height: 2, data: new Uint32Array(8) },
    ]) {
      invalid(() => codec.encode(picture));
    }
  },

  "absent, undefined and null options mean the default"() {
    const nothing = Object.fromEntries(optionNames("EncodeOptions").map((name) => [name, null]));
    const image = { ...grey, origin: null, layout: null, components: null, precision: null };
    for (const options of [undefined, null, {}, nothing]) {
      assert.deepEqual(codec.encode(image, options), codec.encode(grey));
    }
    const file = Object.fromEntries(optionNames("FileOptions").map((name) => [name, null]));
    assert.deepEqual(codec.encodeFile(grey, { ...file, ...jp2 }), codec.encodeFile(grey, jp2));
  },

  "an option of the wrong name, type or range is refused"() {
    const wrong = [
      ...optionNames("EncodeOptions").map((name) => ({ [name]: Symbol("wrong") })),
      { max_working_bytes: 5 },
      { maxThreads: 1 },
      { coding: { decompositionLevels: 256 + 5 } },
      { coding: { decompositionLevels: -1 } },
      { coding: { codeBlockSize: { width: 64 } } },
      { coding: { codeBlockSize: { width: 48, height: 64 } } },
      { coding: { codeBlockSize: { width: 2 ** 32 + 64, height: 64 } } },
      { coding: { codeBlockStyle: "bypass" } },
      { coding: { codeBlockStyle: ["lazy"] } },
      { coding: { htPasses: "cleanup" } },
      { coding: { blockCoder: "classic", htPasses: "refinement" } },
      { coding: { precincts: [] } },
      { coding: { decompositionLevels: 1, precincts: [{ width: 64, height: 64 }] } },
      { coding: { decompositionLevels: 40, precincts: Array(41).fill({ width: 64, height: 64 }) } },
      { quantization: "irreversible" },
      { quantization: { exponent: 32, mantissa: 0 } },
      { quantization: { exponent: 9, mantissa: 2048 } },
      { quantization: [{ exponent: 9 }] },
      { guardBits: 256 + 2 },
      { progression: "lrcp" },
      { componentTransform: 1 },
      { tileSize: { width: 2 ** 32 + 64, height: 64 } },
      { tileProgressions: [{ tile: 2 ** 16, volumes: [] }] },
      { tileProgressions: [{ tile: 0 }] },
      { progressionVolumes: [{}] },
      { progressionVolumes: [null] },
      { progressionVolumes: [{ progression: "LRCP", resolutions: { first: 0 } }] },
      { progressionVolumes: [{ progression: "LRCP", endLayer: 2 ** 16 + 1 }] },
      { comments: "one" },
      { comments: [5] },
      { comments: ["a \u4e2d b"] },
      { comments: ["\u00a4"] },
      { comments: ["\ud83d\ude00"] },
      { comments: ["x".repeat(70000)] },
      { layers: [1, 2] },
      { layers: { kind: "passes" } },
      { layers: { kind: "passes", values: [256 + 1] } },
      { layers: { kind: "bits", values: [1] } },
      { layers: { kind: "millibits_per_sample", values: [null] } },
      { layers: { kind: "bytes", values: Array(65536).fill(1) } },
      { profile: { name: "cinema_2k" } },
      { profile: { name: "cinema_8k", frameRate: { frames: 24, seconds: 1 } } },
      { profile: "cinema_2k" },
      { maxWorkingBytes: 2n ** 64n },
      { maxOutputBytes: -1 },
    ];
    for (const options of wrong) {
      invalid(() => codec.encode(grey, options));
      invalid(() => codec.encodeRequirements(grey, options));
      invalid(() => codec.encodeFile(grey, jp2, options));
    }
    assert.match(
      invalid(() => codec.encode(grey, { coding: { precincts: { width: 3, height: 4 } } })).message,
      /^coding\.precincts\.width must be a power of two$/,
    );
  },

  "a file description of the wrong name, type or range is refused"() {
    const palette = {
      columns: [{ precision: 8 }],
      entries: [[1], [2]],
      mapping: [{ component: 0, column: 0 }],
    };
    const uuid = new Uint8Array(16);
    const resolution = {
      verticalNumerator: 1,
      verticalDenominator: 1,
      verticalExponent: 0,
      horizontalNumerator: 1,
      horizontalDenominator: 1,
      horizontalExponent: 0,
    };
    codec.encodeFile(grey, { ...jp2, palette, captureResolution: resolution });
    const { verticalExponent: _, ...partly } = resolution;
    const wrong = [
      undefined,
      null,
      "jp2",
      {},
      { color: "sRGB" },
      { color: { kind: "icc", profile: uuid } },
      { color: { kind: "restricted_icc" } },
      { color: { kind: "restricted_icc", profile: "sRGB" } },
      { color: { kind: "restricted_icc", profile: uuid } },
      ...optionNames("FileOptions").map((name) => ({ ...jp2, [name]: Symbol("wrong") })),
      { ...jp2, brand: "jp2" },
      { ...jp2, format: "jpx" },
      { ...jp2, palette: { ...palette, columns: [{ precision: 256 + 8 }] } },
      { ...jp2, palette: { ...palette, entries: [[1], [2, 3]] } },
      { ...jp2, palette: { ...palette, entries: [[1], []] } },
      { ...jp2, palette: { ...palette, entries: [[1], [256]] } },
      { ...jp2, palette: { ...palette, entries: [[1], [2n ** 63n]] } },
      { ...jp2, palette: { ...palette, entries: Array(1025).fill([1]) } },
      { ...jp2, palette: { ...palette, mapping: [{ column: 0 }] } },
      { ...jp2, palette: { ...palette, mapping: [{ component: 0, column: 256 }] } },
      { ...jp2, channels: [{ channel: 0 }] },
      { ...jp2, channels: [{ channel: 2 ** 16, kind: "color", association: 1 }] },
      { ...jp2, channels: [{ channel: 0, kind: "color", association: "all" }] },
      { ...jp2, channels: [{ channel: 0, kind: "color", association: 2 ** 16 + 1 }] },
      { ...jp2, captureResolution: partly },
      { ...jp2, captureResolution: { ...resolution, verticalExponent: 128 } },
      { ...jp2, captureResolution: { ...resolution, horizontalNumerator: 2 ** 16 + 1 } },
      { ...jp2, metadata: [{ kind: "exif", data: uuid }] },
      { ...jp2, metadata: [{ kind: "xml", document: "<a/>" }] },
      { ...jp2, metadata: [{ kind: "xml", document: uuid, id: uuid }] },
      { ...jp2, metadata: [{ kind: "uuid", id: new Uint8Array(15), data: uuid }] },
      { ...jp2, metadata: [{ kind: "uuid_info", ids: [uuid], url: 5 }] },
      { ...jp2, metadata: [{ kind: "uuid_info", ids: [uuid], url: "\ud800" }] },
      { ...jp2, metadata: [{ kind: "uuid_info", ids: [uuid], url: "https://example.org/\u4e2d" }] },
      { ...jp2, header: { width: 4, height: 2 } },
      { ...jp2, header: { width: 2 ** 32 + 4, height: 2, components: [{ precision: 8 }] } },
    ];
    const raw = codec.encode(grey);
    for (const description of wrong) {
      invalid(() => codec.encodeFile(grey, description));
      invalid(() => codec.wrapCodestream(raw, description));
    }
    const xml = new TextEncoder().encode("<a/>");
    const whole = codec.encodeFile(grey, {
      ...jp2,
      captureResolution: { ...resolution, verticalExponent: -128, horizontalExponent: 127n },
      metadata: [
        { kind: "xml", document: xml },
        { kind: "uuid_info", ids: [uuid.buffer], url: "https://example.org/%E4%B8%AD" },
      ],
      header: { width: 4, height: 2, components: [{ precision: 8, signed: false }] },
    });
    withDecoder(codec, whole, (decoder) => {
      assert.equal(decoder.info.container.captureResolution.verticalExponent, -128);
      assert.deepEqual(decoder.decode().planes[0], grey.data);
    });
    assert.ok(Buffer.from(whole).includes("https://example.org/%E4%B8%AD"));
  },

  "wrapCodestream takes any bytes, and refuses what is no codestream"() {
    const raw = codec.encode(grey);
    const expected = codec.encodeFile(grey, jp2);
    for (const data of [raw, raw.buffer, new DataView(raw.buffer)]) {
      assert.deepEqual(codec.wrapCodestream(data, jp2), expected);
    }
    invalid(() => codec.wrapCodestream(undefined, jp2));
    assertThrows(() => codec.wrapCodestream(expected, jp2), "InvalidInputError");
  },

  "a JPH file has colour code points"() {
    const expected = fixture("code-points.jph");
    const { width, height, planes } = withDecoder(codec, expected, (decoder) => decoder.decode());
    const image = { width, height, components: planes };
    const options = { coding: { blockCoder: "high_throughput" } };
    const color = { kind: "parameterized", primaries: 12, transfer: 4, matrix: 6 };
    assert.deepEqual(codec.encodeFile(image, { format: "jph", color }, options), expected);
    const wrapped = codec.encode(image, options);
    assert.deepEqual(codec.wrapCodestream(wrapped, { format: "jph", color }), expected);
    const full = codec.wrapCodestream(wrapped, { format: "jph", color: { ...color, fullRange: true } });
    assert.notDeepEqual(full, expected);
    // A JP2 file has no place for them.
    invalid(() => codec.encodeFile(image, { color }));
    for (const given of [
      { matrix: undefined },
      { matrix: 65536 },
      { transfer: -1 },
      { primaries: "bt709" },
      { fullRange: 1 },
      { profile: new Uint8Array(3) },
    ]) {
      const wrong = { ...color, ...given };
      invalid(() => codec.wrapCodestream(wrapped, { format: "jph", color: wrong }));
    }
    invalid(() =>
      codec.wrapCodestream(wrapped, {
        format: "jph",
        color: { kind: "any_icc", profile: new Uint8Array(3), matrix: 1 },
      }),
    );
  },

  "an exception of the caller's passes through and leaves the module working"() {
    const own = new Error("the caller's own");
    const fail = {
      get() {
        throw own;
      },
    };
    const failing = new Proxy({}, fail);
    const getter = (name) => Object.defineProperty({}, name, { ...fail, enumerable: true });
    const samples = Object.defineProperty(new Uint8Array(8), "byteLength", fail);
    for (const call of [
      () => codec.encode(failing),
      () => codec.encode({ ...grey, data: samples }),
      () => codec.encode({ ...grey, origin: failing }),
      () => codec.encode({ width: 4, height: 2, components: [failing] }),
      () => codec.encode({ width: 4, height: 2, components: new Proxy([], fail) }),
      () => codec.encode(grey, failing),
      () => codec.encode(grey, { coding: getter("blockCoder") }),
      () => codec.encode(grey, { comments: [getter("byteLength"), samples] }),
      () => codec.encodeFile(grey, failing),
      () => codec.encodeFile(grey, { ...jp2, metadata: [failing] }),
      () => codec.encodeRequirements(grey, failing),
      () => codec.wrapCodestream(samples, jp2),
      () => codec.encode(grey, { part2: failing }),
      () => codec.encode(grey, { part2: { components: [getter("kernel")] } }),
      () => codec.encode(grey, { part2: { componentStages: [new Proxy([], fail)] } }),
      () => codec.subBandGains(failing),
      () => codec.componentDepths(failing),
      () => codec.decorrelation(grey, new Proxy([], fail), 1),
      () => codec.profileLimits(failing),
    ]) {
      const error = thrown(call);
      assert.ok(error === own || error.name === "InvalidArgumentError", error.stack);
    }
    assert.equal(thrown(() => codec.encode(grey, failing)), own);
    assert.equal(thrown(() => codec.encode({ ...grey, data: samples })), own);
    assert.equal(codec.encode(grey).length, codec.encode(grey).length);
  },

  "options may call the package while they are read"() {
    const expected = codec.encode(grey, { guardBits: 3 });
    const nested = {
      get guardBits() {
        return codec.encode(grey).length > 0 ? 3 : 0;
      },
    };
    assert.deepEqual(codec.encode(grey, nested), expected);
  },

  "a result belongs to JavaScript"() {
    const first = codec.encode(grey);
    const copy = first.slice();
    assert.notEqual(first.buffer, codec.memory.buffer);
    codec.encode({ ...grey, data: new Uint8Array(8) });
    assert.deepEqual(first, copy);
    structuredClone(first.buffer, { transfer: [first.buffer] });
    assert.deepEqual(codec.encode(grey), copy);
  },
});
