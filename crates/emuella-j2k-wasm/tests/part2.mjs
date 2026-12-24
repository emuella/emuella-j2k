// Encodes with the extensions of Part 2: the package's codestreams are the
// native facade's, byte for byte, and so are its refusals and JPX files. The
// cases are those that every adapter repeats, which `part2_encoding.json` has in
// the words of the Python binding.

import assert from "node:assert/strict";

import {
  answers,
  assertThrows,
  fixture,
  load,
  named,
  nativePlanes,
  run,
  withDecoder,
} from "./support.mjs";

const codec = await load();
const { size: [width, height], encoded, refused, decorrelations } = answers("part2_encoding.json");
const invalid = (call) => assertThrows(call, "InvalidArgumentError");

const ARRAYS = { B: Uint8Array, b: Int8Array, H: Uint16Array, h: Int16Array };

/** Text stands for the numbers that JSON has no words for. */
const number = (given) =>
  typeof given === "string" ? { NaN, inf: Infinity, "-inf": -Infinity }[given] : given;
const numbers = (kind, ...values) => ({ kind, values });
const typed = (given) => given && numbers(given[0], ...given[1].map(number));
const step = (exponent, mantissa) => ({ exponent, mantissa });

function quantization(given) {
  if (typeof given === "string") {
    return given;
  }
  return Array.isArray(given[0]) ? given.map((one) => step(...one)) : step(...given);
}

/** The one entry of a record of the manifest, with its name as the `kind`. */
function kind(given) {
  if (given === null || typeof given === "string") {
    return given;
  }
  const [[kind, own]] = Object.entries(given);
  return { kind, ...named(own) };
}

function component({ point_transform, kernel, decomposition, deadzone, trellis }) {
  const own = kind(kernel);
  if (own?.kind === "reversible") {
    own.steps = own.steps.map(([exponent, residue, coefficients]) => ({
      exponent,
      residue,
      coefficients,
    }));
  } else if (own) {
    own.steps = own.steps.map((one) => one.map(number));
    own.scale = number(own.scale);
  }
  const { splits, depths, structure } = decomposition ?? {};
  return {
    pointTransform: kind(point_transform),
    kernel: own,
    decomposition: decomposition && { splits, depths, structure },
    deadzone,
    trellis,
  };
}

/** The image and options of a case. */
function asked({ image, encoder }) {
  const { part2, layers, tile_size, coding, component_transform } = encoder;
  const components = image.map(({ component: { samples, format }, precision, ...one }) => {
    const bytes = fixture(samples.file);
    const array = new ARRAYS[format](bytes.buffer, bytes.byteOffset, width * height);
    return { samples: array, precision, quantization: quantization(one.quantization) };
  });
  const collection = ({ array, offsets, ...own }) => ({
    ...own,
    array: typed(array),
    offsets: typed(offsets),
  });
  const options = {
    coding: named(coding),
    componentTransform: component_transform,
    tileSize: tile_size && { width: tile_size[0], height: tile_size[1] },
    layers: layers && numbers(layers[0], ...layers[1]),
    part2: {
      bypassStart: part2.bypass_start,
      dcOffsets: typed(part2.dc_offsets),
      components: part2.components.map(component),
      componentStages: part2.component_stages.map((stage) => stage.map(collection)),
    },
  };
  return [{ width, height, components }, options];
}

const find = (name) => asked(encoded.find((one) => one.name === name));
/** The image of a case, coded as the options say. */
function picture(name) {
  const [{ components, ...image }] = find(name);
  return { ...image, components: components.map(({ samples, precision }) => ({ samples, precision })) };
}
/** Three components of 8 bits, and one. */
const COLOR = picture("dc-unsigned-8");
const GREY = picture("structure");

const STEP = { quantization: step(9, 100) };
const WIDE = { quantization: step(16, 0) };

const GAMMA = {
  kind: "gamma",
  exponent: 32768,
  toeSlope: 196605,
  threshold: 8192,
  continuityA: 72089,
  continuityB: 6560,
  codedBits: 10,
};
const TABLE = { kind: "table", precision: 10, values: [0, 90, 250, 480, 700, 1000], codedBits: 9 };
const KERNEL = {
  kind: "reversible",
  steps: [
    { exponent: 4, residue: 8, coefficients: [-5, -3] },
    { exponent: 4, residue: 8, coefficients: [3, 1] },
  ],
};
const REAL = {
  kind: "irreversible",
  steps: [[-0.25, -0.1875], [0.1875, 0.0625], [-0.0625]],
  scale: 1.0625,
  startsOdd: true,
};
const DEEPER = { splits: ["both", "both"], depths: [1, 2] };

const ALL = [0, 1, 2];
const SQUARE = { inputs: ALL, outputs: ALL };
const KEPT = {
  inputs: [0, 1],
  outputs: ALL,
  array: numbers("float_32", 0.5, 0.25, 0.75, -0.5, 0.625, 0.3),
};

const same = (actual, expected, name) =>
  assert.ok(Buffer.from(actual).equals(Buffer.from(expected)), name);

const grey = (part2, given) => codec.encode(GREY, { ...given, part2 });
const only = (one, given) => grey({ components: [one] }, given);

await run({
  "encodes are the facade's, and come back as from it"() {
    assert.ok(encoded.length > 25);
    let parts = 0;
    for (const one of encoded) {
      const { name, image } = one;
      const request = asked(one);
      const codestream = codec.encode(...request);
      same(codestream, fixture(one.result.file), name);
      const decoded = withDecoder(codec, codestream, (decoder) => decoder.decode());
      assert.deepEqual([decoded.width, decoded.height], [width, height], name);
      const formats = decoded.components.map(({ precision, signed }) => [precision, signed]);
      const expected = one.decode.components.map(({ precision, signed }) => [precision, signed]);
      assert.deepEqual(formats, expected, name);
      assert.deepEqual(decoded.planes.map((plane) => [...plane]), nativePlanes(one.decode), name);
      if (image.length === 1 && image[0].component.format === "B") {
        const region = { x: 3, y: 2, width: 9, height: 5 };
        const rendered = { mode: "rendered", region };
        const part = withDecoder(codec, codestream, (decoder) => decoder.decode(rendered));
        const row = (y) => decoded.planes[0].subarray(y * width + 3).subarray(0, 9);
        const rows = [2, 3, 4, 5, 6].map(row);
        same(part.planes[0], Buffer.concat(rows), name);
        parts += 1;
      }
      const needs = codec.encodeRequirements(...request);
      assert.equal(Number(needs.componentSamples), one.requirements.component_samples, name);
      assert.equal(Number(needs.codeBlocks), one.requirements.code_blocks, name);
      // Addresses take fewer bytes here.
      const { workingBytes } = needs;
      assert.ok(workingBytes > 0 && workingBytes <= one.requirements.working_bytes, name);
      assert.deepEqual(codec.componentDepths(...request), one.depths, name);
    }
    assert.ok(parts > 10);
  },

  "refusals are the facade's"() {
    assert.ok(refused.length > 50);
    for (const one of refused) {
      const error = invalid(() => codec.encode(...asked(one)));
      assert.equal(error.message, one.result.error.message, one.name);
    }
    // A target quality is one of samples, and a curve codes other values.
    const layers = numbers("psnr_millidecibels", 30_000);
    const curved = invalid(() => only({ pointTransform: GAMMA }, { layers }));
    assert.match(curved.message, /`quality_layers`/);
  },

  "whole numbers can be big"() {
    const given = {
      bypassStart: 3n,
      dcOffsets: numbers("signed_16", 300n),
      components: [{ deadzone: -9000n }],
    };
    const lossy = { ...STEP, coding: { codeBlockStyle: ["bypass"] } };
    const usual = {
      bypassStart: 3,
      dcOffsets: numbers("signed_16", 300),
      components: [{ deadzone: -9000 }],
    };
    same(grey(given, lossy), grey(usual, lossy));
  },

  "a JPX file has every one of the codestreams"() {
    for (const one of encoded) {
      const { name, image } = one;
      const data = fixture(one.result.file);
      const formats = image.map(({ component: { format }, precision }) => ({
        precision,
        signed: format === "b" || format === "h",
      }));
      const key = ({ precision, signed }) => `${precision} ${signed}`;
      const alike = formats.every((format) => key(format) === key(formats[0]));
      const imageHeader = { width, height, components: formats.length };
      const contents = {
        codestreams: [{ data }],
        defaultCodestreamHeader: {
          imageHeader: alike ? { ...imageHeader, sampleFormat: formats[0] } : imageHeader,
          componentFormats: alike ? undefined : formats,
        },
        defaultLayerHeader: {
          colorSpecifications: [{ method: "enumerated", space: formats.length < 3 ? 17 : 16 }],
          channelDefinitions: formats.length !== 2 ? undefined : [
            { channel: 0, kind: 0, association: 1 },
            { channel: 1, kind: 1, association: 0 },
          ],
        },
      };
      const file = codec.writeJpx(contents);
      same(file, fixture(one.jpx.file), name);
      if (one.encoder.part2.component_stages.length > 0) {
        // The caller says what the stages make of the components.
        const unsaid = { ...contents, defaultCodestreamHeader: undefined };
        assert.match(invalid(() => codec.writeJpx(unsaid)).message, /`codestream_headers`/);
      }
      const opened = new codec.JpxFile(file);
      try {
        assert.deepEqual(opened.departures, [], name);
        same(opened.readCodestream(0), data, name);
        const shown = opened.decodeLayer(0).planes;
        // Samples with a sign and those beside opacity are shown as others.
        if (formats.length !== 2 && alike && !formats[0].signed) {
          const alone = nativePlanes(one.decode);
          assert.deepEqual(shown.map((plane) => [...plane]), alone, name);
        }
      } finally {
        opened.free();
      }
    }
  },

  "other files have no place for them"() {
    const options = { part2: { dcOffsets: numbers("signed_16", 1, 2, 3) } };
    const jph = { ...options, coding: { blockCoder: "high_throughput" } };
    for (const [file, given] of [
      [{ color: "srgb" }, options],
      [{ color: "srgb", format: "jph" }, jph],
    ]) {
      const error = invalid(() => codec.encodeFile(COLOR, file, given));
      assert.match(error.message, /`part2`/);
    }
    const writer = new codec.Mj2Writer({ timescale: 25 });
    try {
      const track = writer.addVideoTrack({ timescale: 25, color: "srgb" });
      assert.match(
        invalid(() => writer.encodeFrame(track, COLOR, 1, options)).message,
        /`part2`/,
      );
    } finally {
      writer.free();
    }
  },

  "nothing asked for is an encode without them"() {
    const plain = codec.encode(GREY);
    for (const part2 of [undefined, null, {}, { components: [] }, { components: [{}] }]) {
      same(grey(part2), plain);
    }
    const nothing = { pointTransform: null, deadzone: null, trellis: false, kernel: undefined };
    same(only(nothing), plain);
  },

  "a wrong form is refused by its path"() {
    const at = (given, message) =>
      assert.ok(invalid(() => grey(given)).message.includes(message), message);
    const within = (one, message) => at({ components: [one] }, `part2.components[0].${message}`);
    const collection = (one, message) =>
      at({ componentStages: [[one]] }, `part2.componentStages[0][0]${message}`);
    at([], "part2 must be an object");
    at({ bypass_start: 2 }, "part2 has an unknown name");
    for (const start of [1, 5, 2.5, "2", NaN, -2, 2n ** 70n]) {
      at({ bypassStart: start }, "part2.bypassStart must be");
    }
    at({ dcOffsets: [1] }, "part2.dcOffsets must be an object");
    at({ dcOffsets: { values: [1] } }, "part2.dcOffsets.kind is missing");
    at({ dcOffsets: { kind: "float_32" } }, "part2.dcOffsets.values is missing");
    at({ dcOffsets: numbers("signed_32", 1) }, "part2.dcOffsets.kind must be one of");
    at({ dcOffsets: { kind: "float_64", values: new Float64Array(1) } }, "must be an array");
    for (const [kind, ...values] of [
      ["unsigned_8", -1, 256, 0.5, "1", null, true, NaN],
      ["signed_16", 32768, -32769, 0.5, 2n ** 40n, Infinity],
      ["float_32", "1", null, 1n, undefined, {}],
      ["float_64", "1", null, 1n, [1]],
    ]) {
      for (const value of values) {
        at({ dcOffsets: numbers(kind, value) }, "part2.dcOffsets.values[0] must be");
      }
    }
    at({ components: {} }, "part2.components must be an array");
    at({ components: [null] }, "part2.components[0] must be an object");
    at({ components: [{ dead: 1 }] }, "part2.components[0] has an unknown name");
    for (const deadzone of [32768, -32769, 0.5, "1", NaN]) {
      within({ deadzone }, "deadzone must be");
      within({ deadzone: [0, deadzone] }, "deadzone[1] must be");
    }
    within({ trellis: 1 }, "trellis must be a boolean");
    within({ pointTransform: "gamma" }, "pointTransform must be one of 'sign_magnitude'");
    within({ pointTransform: {} }, "pointTransform.kind is missing");
    within({ pointTransform: { ...GAMMA, exponent: -1 } }, "pointTransform.exponent must be");
    within({ pointTransform: { ...GAMMA, threshold: 2 ** 32 } }, "pointTransform.threshold must be");
    within({ pointTransform: { ...GAMMA, codedBits: 256 } }, "pointTransform.codedBits must be");
    within({ pointTransform: { ...GAMMA, values: [1] } }, "pointTransform has an unknown name");
    within({ pointTransform: { ...TABLE, exponent: 1 } }, "pointTransform has an unknown name");
    within({ pointTransform: { ...TABLE, values: [0, -1] } }, "pointTransform.values[1] must be");
    within({ pointTransform: { ...TABLE, maximum: 2 ** 32 } }, "pointTransform.maximum must be");
    within({ decomposition: {} }, "decomposition.splits is missing");
    within({ decomposition: { splits: ["up"] } }, "decomposition.splits[0] must be one of");
    within({ decomposition: { ...DEEPER, depths: [256] } }, "decomposition.depths[0] must be");
    within({ decomposition: { ...DEEPER, structure: [null] } }, "decomposition.structure[0] must be");
    within({ kernel: { kind: "none" } }, "kernel.kind must be one of");
    within({ kernel: { ...KERNEL, scale: 1 } }, "kernel has an unknown name");
    within({ kernel: { ...REAL, scale: undefined } }, "kernel.scale is missing");
    within({ kernel: { ...REAL, scale: "1" } }, "kernel.scale must be a number");
    within({ kernel: { ...REAL, steps: [1] } }, "kernel.steps[0] must be an array");
    within({ kernel: { ...REAL, steps: [[1n]] } }, "kernel.steps[0][0] must be a number");
    const { residue: _, ...unfinished } = KERNEL.steps[0];
    within({ kernel: { ...KERNEL, steps: [unfinished] } }, "kernel.steps[0].residue is missing");
    collection({ inputs: [0] }, ".outputs is missing");
    collection({ inputs: [65536], outputs: [0] }, ".inputs[0] must be");
    collection({ ...SQUARE, array: numbers("unsigned_8", 1) }, ".array.kind must be one of");
    collection({ ...SQUARE, array: numbers("signed_32", 2 ** 31) }, ".array.values[0] must be");
    collection({ ...SQUARE, offsets: numbers("signed_32", 0.5) }, ".offsets.values[0] must be");
  },

  "a number without an end is refused by the parameter's name"() {
    const lossy = { ...STEP, coding: { decompositionLevels: 2 } };
    for (const value of [NaN, Infinity, -Infinity]) {
      for (const kind of ["float_32", "float_64"]) {
        const offset = () => grey({ dcOffsets: numbers(kind, value) }, lossy);
        assert.match(invalid(offset).message, /`dc_offsets`/);
        const array = { inputs: [0], outputs: [0], array: numbers(kind, value) };
        const staged = () => grey({ componentStages: [[array]] }, { ...lossy, ...WIDE });
        assert.match(invalid(staged).message, /`component_stages`/);
      }
      const scaled = () => only({ kernel: { ...REAL, scale: value } }, lossy);
      assert.match(invalid(scaled).message, /`kernel`/);
    }
  },

  "lists that name one another many times are refused before they are copied"() {
    const together = "the lists of part2 must have at most";
    const wide = Array(1 << 20).fill(0);
    const collection = { inputs: wide, outputs: wide };
    const often = Array(1 << 20).fill(collection);
    const component = { kernel: { ...REAL, steps: Array(1 << 20).fill(wide) } };
    for (const part2 of [
      { componentStages: [often] },
      { componentStages: Array(1 << 20).fill(often) },
      { components: [component] },
      { components: Array(1 << 22).fill({}) },
    ]) {
      const error = invalid(() => grey(part2));
      assert.ok(error.message.includes(together), error.message);
    }
    // A list that says that it is longer than any is not read.
    const long = new Proxy([], {
      get: (list, name) => (name === "length" ? 2 ** 32 : list[name]),
    });
    invalid(() => grey({ components: long }));
  },

  "the gains of sub-bands"() {
    const gains = codec.subBandGains;
    assert.deepEqual(gains({ splits: ["both"] }), [0, 1, 1, 2]);
    assert.deepEqual(gains({ splits: ["horizontal", "vertical"] }), [0, 1, 1]);
    // As many as an encode wants adjustments for.
    const decomposition = { ...DEEPER, structure: ["horizontal", "none", "vertical"] };
    const count = gains(decomposition).length;
    const options = (length) => [
      { decomposition, deadzone: Array(length).fill(1) },
      { coding: { decompositionLevels: 2 }, quantization: Array(length).fill(step(12, 0)) },
    ];
    only(...options(count));
    invalid(() => only(...options(count - 1)));
    assert.match(invalid(() => gains({ splits: ["none"] })).message, /refuses/);
    invalid(() => gains());
    invalid(() => gains({ splits: ["both"], levels: 1 }));
  },

  "the depths of the components of a codestream"() {
    const depths = (part2) => codec.componentDepths(COLOR, { ...WIDE, part2 });
    assert.deepEqual(depths(), [8, 8, 8]);
    const eighth = {
      ...SQUARE,
      array: numbers("float_32", 1, 0, 0, 0, 1, 0, 0, 0, 0.125),
      offsets: numbers("signed_16", 128, 128, 128),
    };
    assert.deepEqual(depths({ componentStages: [[eighth]] }), [8, 8, 11]);
    assert.equal(depths({ componentStages: [[KEPT]] }).length, 2);
    const error = invalid(() => depths({ componentStages: [[{ inputs: [], outputs: [] }]] }));
    assert.match(error.message, /`component_stages`/);
  },

  "decorrelation is the facade's, and its arrays go into a stage"() {
    for (const { case: name, components, kept: count, ...expected } of decorrelations) {
      const [image, options] = find(name);
      const found = codec.decorrelation(image, components, count, options);
      assert.deepEqual(found.array, numbers("float_32", ...expected.array), name);
      assert.deepEqual(found.offsets, numbers("float_32", ...expected.offsets), name);
      assert.deepEqual(found.variances, expected.variances, name);
    }
    const components = [2, 0, 1];
    for (const count of [1, 2]) {
      const { array, offsets, variances } = codec.decorrelation(COLOR, components, count);
      const inputs = ALL.slice(0, count);
      const part2 = { componentStages: [[{ inputs, outputs: components, array, offsets }]] };
      const codestream = codec.encode(COLOR, { ...WIDE, part2 });
      const back = withDecoder(codec, codestream, (decoder) => decoder.decode());
      assert.equal(back.planes.length, 3);
      // What is left out varies as its variance says, but for rounding.
      const errors = back.planes.map((plane, index) =>
        plane.reduce((sum, sample, at) => sum + (sample - COLOR.components[index].samples[at]) ** 2, 0),
      );
      const error = errors.reduce((sum, one) => sum + one) / (width * height);
      const missing = variances.slice(count).reduce((sum, one) => sum + one, 0);
      assert.ok(error < missing + 1.5, `${error} for ${missing}`);
    }
    for (const [components, kept] of [
      [[], 0],
      [[0, 0], 1],
      [[3], 1],
      [[0, 1], 3],
      [[0, 1], 0],
    ]) {
      invalid(() => codec.decorrelation(COLOR, components, kept));
    }
    invalid(() => codec.decorrelation(COLOR, [0, 65536], 1));
    invalid(() => codec.decorrelation(COLOR, [0, 1], 1.5));
    invalid(() => codec.decorrelation(COLOR, new Uint16Array(2), 1));
    assertThrows(
      () => codec.decorrelation(COLOR, ALL, 1, { maxWorkingBytes: 1 }),
      "ResourceLimitError",
    );
  },
});
