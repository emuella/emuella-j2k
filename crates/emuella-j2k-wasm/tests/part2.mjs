// Encodes with the extensions of Part 2: the package's codestreams are the
// native facade's, byte for byte, and so are its refusals. The cases are those
// that every adapter repeats, under the same names.

import assert from "node:assert/strict";

import { answers, assertThrows, fixture, hash, load, run, withDecoder } from "./support.mjs";

const codec = await load();
const { width, height, cases, decorrelation } = answers("part2.json");
const invalid = (call) => assertThrows(call, "InvalidArgumentError");

/** The planes of a picture, as the images of this package take them. */
function planes(name) {
  const bytes = fixture(`part2/${name}`);
  if (name === "signed") {
    return [{ samples: new Int16Array(bytes.buffer, bytes.byteOffset), precision: 12 }];
  }
  const size = width * height;
  return Array.from({ length: bytes.length / size }, (_, index) => ({
    samples: bytes.subarray(index * size, (index + 1) * size),
  }));
}

/** A picture, each component coded as the entry of `coded` with its number. */
const image = (name, coded = []) => ({
  width,
  height,
  components: planes(name).map((plane, index) => ({ ...plane, ...coded[index] })),
});

const step = (exponent, mantissa) => ({ exponent, mantissa });
const STEP = { quantization: step(9, 100) };
const WIDE = { quantization: step(16, 0) };
const RAW = { coding: { codeBlockStyle: ["bypass"] } };
const HT = { coding: { blockCoder: "high_throughput" } };

const GAMMA = {
  kind: "gamma",
  exponent: 32768,
  toeSlope: 196605,
  threshold: 8192,
  continuityA: 72089,
  continuityB: 6560,
  codedBits: 10,
};
const LINE = { ...GAMMA, exponent: 0, toeSlope: 65535, threshold: 0, continuityA: 65535, continuityB: 0 };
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
const numbers = (kind, ...values) => ({ kind, values });
const KEPT = {
  inputs: [0, 1],
  outputs: ALL,
  array: numbers("float_32", 0.5, 0.25, 0.75, -0.5, 0.625, 0.3),
};
const kept = { ...KEPT, offsets: numbers("signed_16", 90, 100, 110) };
const apart = [
  { inputs: [2], outputs: [0] },
  { inputs: [0, 1], outputs: [1, 2], array: numbers("signed_16", 1, 0, 3, 1) },
];
const realStage = {
  ...SQUARE,
  array: numbers("float_64", 0.6, 0.8, 0, -0.8, 0.6, 0.1, 0, 0.1, 1),
  offsets: numbers("float_64", 100, 0.1, -3e-2),
};

const offsets = (given, kind, ...values) => [{ dcOffsets: numbers(kind, ...values) }, given];
const component = (one, given) => [{ components: [one] }, given];
const stage = (one, given = WIDE) => [{ componentStages: [[one]] }, given];
const together = {
  dcOffsets: numbers("signed_16", 500, 250, 128),
  components: [
    { pointTransform: GAMMA, decomposition: DEEPER, kernel: REAL, trellis: true },
    { pointTransform: TABLE, deadzone: 4000 },
    { kernel: KERNEL },
  ],
};
const MIXED = [{}, {}, { quantization: "reversible" }];
const staged = {
  components: [
    { pointTransform: GAMMA, decomposition: DEEPER, kernel: REAL, trellis: true },
    { deadzone: 4000 },
    { pointTransform: TABLE },
  ],
  componentStages: [[kept], apart],
};

/** For each case `part2`, other options, and how each component is coded. */
const ASKED = {
  "bypass start 2": [{ bypassStart: 2 }, RAW],
  "bypass start 3": [{ bypassStart: 3n }, RAW],
  "bypass start 4": [{ bypassStart: 4 }, RAW],
  "offsets unsigned 8": offsets({}, "unsigned_8", 90, 0, 255n),
  "offsets signed 16": offsets({}, "signed_16", -3, 120, 300n),
  "offsets float 32": offsets(STEP, "float_32", 100.25, -0.1, 1.5e2),
  "offsets float 64": offsets(STEP, "float_64", 100.1, 0, -2.5e-3),
  "deadzone of all": component({ deadzone: -9000 }, STEP),
  "deadzones": component(
    { deadzone: [0, 32767, -32768, 1, -1, 500n, -12000] },
    { quantization: [9, 9, 9, 10, 9, 9, 10].map((exponent) => step(exponent, 64)) },
  ),
  "trellis": component({ trellis: true }, STEP),
  "trellis and deadzone of components": [
    { components: [{ trellis: true }, { deadzone: -9000 }, {}] },
    STEP,
  ],
  "sign and magnitude": component({ pointTransform: "sign_magnitude" }),
  "gamma": component({ pointTransform: GAMMA }),
  "table": component({ pointTransform: TABLE }),
  "table of signed samples": component({
    pointTransform: {
      ...TABLE,
      codedBits: 13,
      codedSigned: true,
      minimum: 2 ** 30,
      maximum: 3 * 2 ** 30,
    },
  }),
  "splits": component({ decomposition: { splits: ["horizontal", "both"] } }),
  "depths": component({ decomposition: DEEPER }),
  "structure": component({
    decomposition: { splits: ["both", "both"], depths: [2], structure: ["none", "vertical", "both"] },
  }),
  "reversible kernel": component({ kernel: KERNEL }),
  "irreversible kernel": component({ kernel: REAL }, STEP),
  "stage of 16 and 32 bits": stage({
    ...SQUARE,
    array: numbers("signed_16", 1, 0, 0, -1, 1, 0, 2, 1, 1),
    offsets: numbers("signed_32", 100, -20, 70000),
  }),
  "stage of 32 bits and float": stage({
    ...SQUARE,
    array: numbers("signed_32", 2, 0, 1, 0, 1, 0, -1, 0, 1),
    offsets: numbers("float_32", 0.5, 1.25e2, -0.1),
  }),
  "stage of 64 bits": stage(realStage),
  "stage of fewer components": stage(kept),
  "two stages": [{ componentStages: [apart, [realStage]] }, WIDE],
  "together": [{ ...together, bypassStart: 3 }, { ...RAW, quantization: step(12, 7) }, MIXED],
  "together in high throughput": [together, { ...HT, quantization: step(12, 7) }, MIXED],
  "together with stages": [{ ...staged, bypassStart: 2 }, { ...RAW, ...WIDE }],
  "together with stages in high throughput": [staged, { ...HT, ...WIDE }],

  "a start without a bypass": [{ bypassStart: 3 }],
  "too few offsets": offsets(STEP, "signed_16", 1, 2),
  "an infinite offset": offsets(STEP, "float_32", 1e99, 0, 0),
  "a fraction without quantisation": offsets({}, "float_64", 0.5, 0, 0),
  "an offset far from the samples": offsets({}, "float_64", 1e300, 0, 0),
  "a gamma curve of signs": component({ pointTransform: GAMMA }),
  "a gamma curve without an exponent": component({ pointTransform: LINE }),
  "a gamma parameter over 24 bits": component({
    pointTransform: { ...LINE, exponent: 2 ** 32 - 1 },
  }),
  "a table that falls": component({ pointTransform: { ...TABLE, values: [0, 500, 400] } }),
  "a table of one value": component({ pointTransform: { ...TABLE, values: [7] } }),
  "coded values of 28 bits": component({ pointTransform: { ...TABLE, codedBits: 28 } }),
  "a deadzone without quantisation": component({ deadzone: 100 }),
  "deadzones beside a derived step": component({ deadzone: [1, 2, 3] }, STEP),
  "a trellis without quantisation": component({ trellis: true }),
  "a trellis and a deadzone": component({ trellis: true, deadzone: 100 }, STEP),
  "fewer splits than levels": component({ decomposition: { splits: ["horizontal"] } }),
  "a level that does not split": component({ decomposition: { splits: ["none", "both"] } }),
  "a depth of four": component({ decomposition: { ...DEEPER, depths: [4] } }),
  "a structure that ends within a level": component({
    decomposition: { splits: ["both", "both"], depths: [3], structure: ["both"] },
  }),
  "a kernel of no gain": component({ kernel: { ...KERNEL, steps: KERNEL.steps.slice(0, 1) } }),
  "a reversible kernel with quantisation": component({ kernel: KERNEL }, STEP),
  "an irreversible kernel without quantisation": component({ kernel: REAL }),
  "a scale of zero": component({ kernel: { ...REAL, scale: 0 } }, STEP),
  "an infinite coefficient": component(
    { kernel: { ...REAL, scale: 1, steps: [[-Infinity]] } },
    STEP,
  ),
  "a stage without quantisation": stage(SQUARE, {}),
  "an array without an inverse": stage({
    ...SQUARE,
    array: numbers("signed_16", 1, 1, 0, 1, 1, 0, 0, 0, 1),
  }),
  "an array of another size": stage({ ...SQUARE, array: numbers("float_64", 1, 0) }),
  "an infinite element": stage({ ...SQUARE, offsets: numbers("float_32", 0, -1e39, 0) }),
  "a component that no collection makes": stage({ inputs: [0, 1], outputs: [0, 1] }),
  "more components than the image has": stage({ inputs: [0, 1, 2, 3], outputs: ALL }),
  "a stage and offsets": [
    { componentStages: [[SQUARE]], dcOffsets: numbers("unsigned_8", 1, 2, 3) },
    WIDE,
  ],
  "a stage and a transform": stage(SQUARE, { ...WIDE, componentTransform: true }),
  "a trellis of no coded component": [
    { componentStages: [[KEPT]], components: [{}, {}, { trellis: true }] },
    WIDE,
  ],
  "a quality of a curve": component(
    { pointTransform: GAMMA },
    { layers: { kind: "psnr_millidecibels", values: [30_000] } },
  ),
};

/** The image and options of a case, which has two levels. */
function asked({ name, picture }) {
  const [part2, given = {}, coded] = ASKED[name];
  const coding = { ...given.coding, decompositionLevels: 2 };
  return [image(picture, coded), { ...given, coding, part2 }];
}

const same = (actual, expected, name) =>
  assert.ok(Buffer.from(actual).equals(Buffer.from(expected)), name);
const encoded = cases.filter(({ result }) => result.file);

const grey = (part2, given) => codec.encode(image("grey"), { ...given, part2 });
const only = (one, given) => grey({ components: [one] }, given);

await run({
  "every case is asked for"() {
    assert.deepEqual(new Set(Object.keys(ASKED)), new Set(cases.map(({ name }) => name)));
    assert.equal(Object.keys(ASKED).length, cases.length);
  },

  "encodes are the facade's, and come back as from it"() {
    for (const one of encoded) {
      const { name, result } = one;
      const codestream = codec.encode(...asked(one));
      same(codestream, fixture(result.file), name);
      const { answer } = result;
      const decoded = withDecoder(codec, codestream, (decoder) => decoder.decode());
      assert.deepEqual([decoded.width, decoded.height], [answer.width, answer.height], name);
      const formats = decoded.components.map((component) => [
        component.precision,
        component.signed,
        component.width,
        component.height,
      ]);
      assert.deepEqual(formats, answer.components, name);
      assert.equal(hash(decoded.planes), answer.hash, name);
      if (one.picture === "grey") {
        const region = { x: 3, y: 2, width: 9, height: 5 };
        const options = { mode: "rendered", region };
        const part = withDecoder(codec, codestream, (decoder) => decoder.decode(options));
        const row = (y) => decoded.planes[0].subarray(y * decoded.width + 3).subarray(0, 9);
        const rows = [2, 3, 4, 5, 6].map(row);
        same(part.planes[0], Buffer.concat(rows), name);
      }
      const { workingBytes } = codec.encodeRequirements(...asked(one));
      assert.ok(workingBytes > 0, name);
    }
  },

  "refusals are the facade's"() {
    for (const one of cases.filter(({ result }) => result.message)) {
      const error = invalid(() => codec.encode(...asked(one)));
      assert.equal(error.message, one.result.message, one.name);
    }
  },

  "a JPX file has every one of the codestreams"() {
    for (const one of encoded) {
      const { name, picture } = one;
      const data = codec.encode(...asked(one));
      const space = picture === "color" ? 16 : 17;
      const contents = {
        codestreams: [{ data }, { data }],
        layerHeaders: [{}, {}],
        defaultLayerHeader: { colorSpecifications: [{ method: "enumerated", space }] },
      };
      if (ASKED[name][0].componentStages) {
        // The caller says what the stages make of its components.
        assert.match(invalid(() => codec.writeJpx(contents)).message, /`codestream_headers`/);
        const imageHeader = { width, height, components: 3, sampleFormat: { precision: 8 } };
        contents.defaultCodestreamHeader = { imageHeader };
      }
      const file = codec.writeJpx(contents);
      const opened = new codec.JpxFile(file);
      try {
        assert.deepEqual(opened.departures, [], name);
        same(opened.readCodestream(1), data, name);
        const alone = withDecoder(codec, data, (decoder) => decoder.decode());
        // Greys with signs have black at 0, and a layer has no signs.
        const shown = (sample) => Math.round((Math.max(sample, 0) * 4095) / 2047);
        const colors =
          picture === "signed" ? alone.planes.map((plane) => plane.map(shown)) : alone.planes;
        assert.equal(hash(opened.decodeLayer(1).planes), hash(colors), name);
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
      const error = invalid(() => codec.encodeFile(image("color"), file, given));
      assert.match(error.message, /`part2`/);
    }
    const writer = new codec.Mj2Writer({ timescale: 25 });
    try {
      const track = writer.addVideoTrack({ timescale: 25, color: "srgb" });
      assert.match(
        invalid(() => writer.encodeFrame(track, image("color"), 1, options)).message,
        /`part2`/,
      );
    } finally {
      writer.free();
    }
  },

  "nothing asked for is an encode without them"() {
    const plain = codec.encode(image("grey"));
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
    const depths = (part2) => codec.componentDepths(image("color"), { ...WIDE, part2 });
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
    const picture = image("color");
    const components = [2, 0, 1];
    for (const { kept: count, ...expected } of decorrelation) {
      const found = codec.decorrelation(picture, components, count);
      assert.deepEqual(found, expected);
      const { array, offsets } = found;
      const inputs = ALL.slice(0, count);
      const part2 = { componentStages: [[{ inputs, outputs: components, array, offsets }]] };
      const codestream = codec.encode(picture, { ...WIDE, part2 });
      const back = withDecoder(codec, codestream, (decoder) => decoder.decode());
      assert.equal(back.planes.length, 3);
      // What is left out varies as its variance says, but for rounding.
      const errors = back.planes.map((plane, index) =>
        plane.reduce((sum, sample, at) => sum + (sample - picture.components[index].samples[at]) ** 2, 0),
      );
      const error = errors.reduce((sum, one) => sum + one) / (width * height);
      const missing = found.variances.slice(count).reduce((sum, one) => sum + one, 0);
      assert.ok(error < missing + 1.5, `${error} for ${missing}`);
    }
    for (const [components, kept] of [
      [[], 0],
      [[0, 0], 1],
      [[3], 1],
      [[0, 1], 3],
      [[0, 1], 0],
    ]) {
      invalid(() => codec.decorrelation(picture, components, kept));
    }
    invalid(() => codec.decorrelation(picture, [0, 65536], 1));
    invalid(() => codec.decorrelation(picture, [0, 1], 1.5));
    invalid(() => codec.decorrelation(picture, new Uint16Array(2), 1));
    assertThrows(
      () => codec.decorrelation(picture, ALL, 1, { maxWorkingBytes: 1 }),
      "ResourceLimitError",
    );
  },
});
