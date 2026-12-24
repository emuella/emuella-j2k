// Writing JPX files through the package. The fixtures are what the facade
// writes of project-authored contents (`jpx_fixtures.rs` of the C interface),
// so the same contents here must give the same bytes.

import assert from "node:assert/strict";

import { assertThrows, fixture, load, run, thrown } from "./support.mjs";

const codec = await load();
const data = (name) => fixture(`${name}.jpx`);
const invalid = (call) => assertThrows(call, "InvalidArgumentError");
const bytes = (text) => new TextEncoder().encode(text);
const same = (written, expected) => assert.ok(Buffer.from(written).equals(Buffer.from(expected)));

function withFile(file, use) {
  const opened = new codec.JpxFile(file);
  try {
    return use(opened);
  } finally {
    opened.free();
  }
}

const range = (count) => Array.from({ length: count }, (_, index) => index);
const readStreams = (file, count = file.info.codestreams) =>
  range(count).map((index) => ({ data: file.readCodestream(index) }));
const enumerated = (space) => ({ colorSpecifications: [{ method: "enumerated", space }] });
const GREY = 17;
const SRGB = 16;

/** A grey codestream of 4 by 3 samples. */
const grey = (first = 0) =>
  codec.encode({ width: 4, height: 3, data: Uint8Array.from(range(12), (one) => first + one) });
const one = (given) => ({
  codestreams: [{ data: grey() }],
  defaultLayerHeader: enumerated(GREY),
  ...given,
});
const shown = (x, y, life) => ({ offset: { x, y }, life });

/** The contents of `presented.jpx`, written by hand. */
function presented(codestreams) {
  const file = { in: "file" };
  const extended = { in: "layer_extension", extension: 0 };
  const uuid = (id, given) => ({
    kind: "identified",
    id: bytes(id),
    data: Uint8Array.of(9, 0, 255),
    ...given,
  });
  return {
    codestreams,
    defaultLayerHeader: enumerated(GREY),
    codestreamHeaders: [{}, {}, {}, {}],
    layerHeaders: [{}, {}, {}, {}],
    composition: {
      width: 6,
      height: 4,
      repeats: 2,
      instructionSets: [
        { instructions: [{ ...shown(0, 0, 0), nextUse: 4, size: { width: 6, height: 4 } }] },
        { instructions: [{ ...shown(1, 1, 8), crop: { x: 1, y: 0, width: 2, height: 2 } }] },
        { instructions: [{ ...shown(3, 0, 9n), quarterTurns: 1, flipped: true, persist: false }] },
        { instructions: [shown(2, 2, 5), shown(4, 1, 6)], tick: 20 },
      ],
    },
    extensions: [
      {
        repetitions: 2,
        codestreamHeaders: [{}, {}],
        groups: [
          {
            layerHeaders: [{}],
            instructionSets: [{ instructions: [shown(3, 2, 15)], repeats: null }],
          },
          { layerHeaders: [{}], instructionSets: [{ instructions: [shown(0, 2, 11)] }] },
        ],
        start: 400,
        frames: 2,
      },
      {
        repetitions: 1,
        codestreamHeaders: [{}],
        groups: [{ layerHeaders: [{}], instructionSets: [{ instructions: [{ life: null }] }] }],
        start: 500,
      },
    ],
    metadata: [
      { kind: "association" },
      {
        place: file,
        parent: 0,
        kind: "number_list",
        numbers: [
          { kind: "rendered_result" },
          { kind: "codestream", index: 3 },
          { kind: "layer", index: 1 },
        ],
      },
      { parent: 0, kind: "group" },
      { parent: 2, kind: "label", text: "Größe, 大きさ" },
      uuid("project-metadata", { parent: 2 }),
      uuid("header--metadata", { place: { in: "jp2_header" }, type: "uuid" }),
      { place: { in: "codestream_header", codestream: 0 }, kind: "label", text: "a codestream" },
      { place: { in: "layer_header", layer: 2 }, kind: "label", text: "a layer" },
      { place: extended, kind: "association" },
      {
        place: extended,
        parent: 8,
        kind: "number_list",
        numbers: [
          { kind: "codestream", index: 5 },
          { kind: "layer", index: 4 },
        ],
      },
      { place: extended, parent: 8, kind: "label", text: "of each repetition" },
      uuid("repeated-details", { place: extended, parent: 8 }),
      {
        place: { in: "extension_codestream_header", extension: 0, header: 1 },
        kind: "label",
        text: "a repeated codestream",
      },
      {
        place: { in: "extension_layer_header", extension: 0, header: 0 },
        kind: "label",
        text: "a repeated layer",
      },
    ],
  };
}

await run({
  "a still picture for a baseline reader has the facade's bytes"() {
    const expected = data("still");
    withFile(expected, (file) => {
      const contents = {
        codestreams: readStreams(file),
        defaultLayerHeader: enumerated(SRGB),
        metadata: [{ kind: "contents", type: "xml ", data: bytes("<still/>") }],
        baseline: true,
      };
      same(codec.writeJpx(contents), expected);
      // The metadata as the reader has it, and every other property absent.
      const metadata = file.metadata();
      const read = { ...contents, metadata, extensions: null, composition: undefined };
      same(codec.writeJpx(read), expected);
    });
  },

  "what a file says of its codestreams and layers makes that file again"() {
    const expected = data("described");
    withFile(expected, (file) => {
      const { codestreams: count, layerCount, requirements } = file.info;
      const codestreams = readStreams(file);
      codestreams[3].pieces = file.codestream(3).fragments.map(({ length }) => length);
      const layers = (from) => range(layerCount).map((index) => from.layer(index));
      const layerHeaders = layers(file);
      // Its codestreams have the default header, but for these.
      const described = file.codestream(0);
      const { imageHeader, componentFormats, ...unstated } = described;
      const codestreamHeaders = range(count).map((index) => (index === 0 ? unstated : {}));
      const contents = {
        codestreams,
        defaultLayerHeader: enumerated(GREY),
        codestreamHeaders,
        layerHeaders,
        vendorFeatures: requirements.vendor.map(({ id }) => ({ id, display: true })),
      };
      same(codec.writeJpx(contents), expected);
      // All that the reader says of a codestream can be stated.
      assert.equal(componentFormats.length, imageHeader.components);
      const headers = [described, ...codestreamHeaders.slice(1)];
      withFile(codec.writeJpx({ ...contents, codestreamHeaders: headers }), (again) => {
        assert.deepEqual(again.codestream(0).imageHeader, imageHeader);
        assert.deepEqual(layers(again), layers(file));
      });
    });
  },

  "a composition, extensions and metadata have the facade's bytes"() {
    const expected = data("presented");
    withFile(expected, (file) => {
      const contents = presented(readStreams(file));
      same(codec.writeJpx(contents), expected);
      // With the instructions and metadata as the reader has them.
      const { repeats, instructionSets } = file.info.composition;
      const sets = instructionSets.map((set, index) => ({
        ...set,
        instructions: file.instructions(index),
      }));
      const composition = { ...contents.composition, repeats, instructionSets: sets };
      const read = { ...contents, composition, metadata: file.metadata() };
      same(codec.writeJpx(read), expected);
    });
  },

  "a codestream is cut into pieces, and they are put in order"() {
    const expected = data("pieces");
    withFile(expected, (file) => {
      const stream = file.readCodestream(0);
      const contents = {
        codestreams: [{ data: stream, pieces: [40, stream.length - 40] }],
        defaultLayerHeader: enumerated(GREY),
        pieceOrder: [
          { codestream: 0, piece: 1 },
          { codestream: 0, piece: 0 },
        ],
      };
      same(codec.writeJpx(contents), expected);
    });
  },

  "a codestream whose depths the contents state has the facade's bytes"() {
    const expected = data("stages");
    withFile(expected, (file) => {
      const described = file.codestream(0);
      assert.equal(described.imageHeader.sampleFormat, null);
      const contents = {
        codestreams: readStreams(file),
        defaultLayerHeader: enumerated(SRGB),
        defaultCodestreamHeader: {
          imageHeader: { width: 7, height: 5, components: 3 },
          componentFormats: [8, 12, 8].map((precision) => ({ precision })),
        },
      };
      same(codec.writeJpx(contents), expected);
      same(codec.writeJpx({ ...contents, defaultCodestreamHeader: described }), expected);
    });
  },

  "groups of codestreams, codestreams in part 15 and all forms of bytes"() {
    const fast = codec.encode(
      { width: 4, height: 3, data: new Uint8Array(12).fill(9) },
      { coding: { blockCoder: "high_throughput" } },
    );
    const inner = grey(100);
    const at = { x: 1, y: 1 };
    const file = codec.writeJpx(
      one({
        codestreams: [{ data: grey().buffer }, { data: new DataView(fast.buffer) }],
        codestreamGroups: [[{ data: inner }, [{ data: grey(50) }]]],
        // No layer is of those in a group.
        layerHeaders: range(2).map((codestream) => ({
          registration: {
            grid: at,
            codestreams: [{ codestream, resolution: at, offset: { x: 0, y: 0 } }],
          },
        })),
      }),
    );
    withFile(file, (opened) => {
      assert.deepEqual(opened.departures, []);
      const { codestreams, layers } = opened.info;
      assert.deepEqual([codestreams, layers], [4, 2]);
      for (const [index, expected] of [grey(), fast, inner, grey(50)].entries()) {
        assert.deepEqual(opened.readCodestream(index), expected);
      }
      assert.equal(opened.decodeLayer(1).planes[0][11], 9);
    });
  },

  "an animation is shown as it was described"() {
    const file = codec.writeJpx(
      one({
        codestreams: [0, 20, 40].map((first) => ({ data: grey(first) })),
        composition: {
          width: 4,
          height: 3,
          repeats: null,
          instructionSets: [{ instructions: [40, 50, 60].map((life) => ({ life })) }],
        },
      }),
    );
    withFile(file, (opened) => {
      assert.equal(opened.info.composition.repeats, null);
      const frames = opened.compose();
      const steps = range(3).map(() => frames.next().value);
      const seen = steps.map(({ image, duration }) => [image.planes[0][1], duration]);
      assert.deepEqual(seen, [[1, 40], [21, 50], [41, 60]]);
      frames.free();
    });
  },

  "null is no end, and an absent number the default"() {
    const composition = (given, life) => ({
      width: 4,
      height: 3,
      ...given,
      instructionSets: [{ ...given, instructions: [life] }],
    });
    const read = (given, life) =>
      withFile(codec.writeJpx(one({ composition: composition(given, life) })), (file) => {
        const { repeats: all, instructionSets } = file.info.composition;
        return [all, instructionSets[0].repeats, file.instructions(0)[0].life];
      });
    assert.deepEqual(read({}, { persist: false }), [0, 0, 0]);
    assert.deepEqual(read({ repeats: undefined }, { life: undefined, flipped: true }), [0, 0, 0]);
    assert.deepEqual(read({ repeats: null }, { life: null }), [null, null, null]);
    assert.deepEqual(read({ repeats: 3 }, { life: 7 }), [3, 3, 7]);
  },

  "every part of a description is checked, and named in the refusal"() {
    const set = (instructions, given) => ({
      composition: { width: 4, height: 3, instructionSets: [{ instructions, ...given }] },
    });
    const header = (given) => ({ defaultLayerHeader: { ...enumerated(GREY), ...given } });
    const color = (given) => ({ defaultLayerHeader: { colorSpecifications: [given] } });
    const box = (given) => ({ metadata: [given] });
    const deep = [];
    deep.push(deep);
    for (const [given, message] of [
      [{ codestreams: undefined }, "contents.codestreams is missing"],
      [{ codestreams: {} }, "contents.codestreams must be an array"],
      [{ codestreams: [grey()] }, "contents.codestreams[0] has an unknown name"],
      [{ codestreams: [{ data: [1] }] }, "contents.codestreams[0].data must be a typed array"],
      [{ codestreams: [{ data: grey(), pieces: [-1] }] }, "pieces[0] must be an integer"],
      [{ codestreamGroups: [{ data: grey() }] }, "contents.codestreamGroups[0] must be an array"],
      [{ codestreamGroups: [deep] }, "at most 32 groups"],
      [{ pieceOrder: [[0, 0]] }, "contents.pieceOrder[0] must be an object"],
      [{ defaultLayerHeader: null }, "contents.defaultLayerHeader is missing"],
      [{ layerHeaders: [null] }, "contents.layerHeaders[0] must be an object"],
      [{ codestreamHeaders: [{ image: {} }] }, "contents.codestreamHeaders[0] has an unknown name"],
      [
        { codestreamHeaders: [{ imageHeader: { width: 1, height: 1 } }] },
        "contents.codestreamHeaders[0].imageHeader.components is missing",
      ],
      [
        { defaultCodestreamHeader: { componentFormats: [null] } },
        "contents.defaultCodestreamHeader.componentFormats[0] must be an object",
      ],
      [color({ method: "icc" }), "colorSpecifications[0].method must be one of 'enumerated'"],
      [color({ method: "enumerated", profile: grey() }), "has an unknown name: profile"],
      [color({ method: "enumerated" }), "space is missing"],
      [color({ method: "any_icc" }), "profile is missing"],
      [color({ method: "vendor", id: grey(), parameters: grey() }), "id must have 16 bytes"],
      [
        color({ method: "enumerated", space: GREY, precedence: 128 }),
        "precedence must be an integer from -2^7",
      ],
      [header({ opacity: { kind: "last_channel", channels: 1 } }), "unknown name: channels"],
      [header({ opacity: { kind: "chroma_key", channels: 1 } }), "opacity.values is missing"],
      [header({ registration: { codestreams: [] } }), "registration.grid is missing"],
      [
        header({ pixelFormats: [{ channel: 0, format: "integer", bits: 3 }] }),
        "pixelFormats[0].bits is of",
      ],
      [header({ pixelFormats: [{ channel: 0, format: "fixed_point" }] }), "bits is missing"],
      [header({ resolution: { capture: {} } }), "capture.verticalNumerator is missing"],
      [set([]), "instructionSets[0].instructions must be one instruction or more"],
      [set([{ size: { width: 1, height: 1 } }, {}]), "all or none have a size"],
      [set([{ crop: { x: 0, y: 0, width: 0, height: 1 } }]), "neither of them empty"],
      [set([{ quarterTurns: 4 }]), "at most 3 quarterTurns"],
      [set([{ life: 2 ** 31 - 1 }]), "life below"],
      [set([{ life: "1" }]), "instructions[0].life must be an integer"],
      [set([{ persist: 1 }]), "instructions[0].persist must be a boolean"],
      [set([{}], { reserved: "a reason" }), "that the standard reserves cannot be written"],
      [set([{}], { instruction: 0 }), "has an unknown name: instruction"],
      [{ layerHeaders: [{ codestream: 0 }] }, "has an unknown name: codestream"],
      [{ composition: { width: 4, height: 3 } }, "composition.instructionSets is missing"],
      [{ extensions: [{ repetitions: 1 }] }, "contents.extensions[0].groups is missing"],
      [box({ kind: "contents", data: grey() }), "contents.metadata[0].type is missing"],
      [box({ kind: "contents", data: grey(), type: "xml" }), "string of 4 characters"],
      [box({ kind: "contents", data: grey(), type: "xmĀ " }), "string of 4 characters"],
      [box({ kind: "label", data: grey() }), "has an unknown name: data"],
      [box({ kind: "label", text: "\ud800" }), "text has half of a surrogate pair"],
      [box({ kind: "association", place: { in: "file", layer: 0 } }), "unknown name: layer"],
      [box({ kind: "association", place: { in: "layer_header" } }), "place.layer is missing"],
      [
        box({ kind: "number_list", numbers: [{ kind: "rendered_result", index: 0 }] }),
        "numbers[0] has an unknown name: index",
      ],
      [box({ kind: "number_list", numbers: [{ kind: "layer" }] }), "index is missing"],
      [{ statedFeatures: [65536] }, "contents.statedFeatures[0] must be an integer"],
      [{ vendorFeatures: [{ id: grey() }] }, "contents.vendorFeatures[0].id must have 16 bytes"],
      [{ baseline: 1 }, "contents.baseline must be a boolean"],
      [{ base: true }, "contents has an unknown name: base"],
    ]) {
      const { message: said } = invalid(() => codec.writeJpx(one(given)));
      assert.ok(said.includes(message), `${message}: ${said}`);
    }
    for (const contents of [undefined, null, [], "jpx"]) {
      invalid(() => codec.writeJpx(contents));
    }
  },

  "lists have an end, however they are named and whatever they say"() {
    const most = 2 ** 20;
    const refused = (given) => {
      const { message } = invalid(() => codec.writeJpx(one(given)));
      assert.ok(message.includes(`at most ${most} entries together`), message);
    };
    // With the codestream and its colour, that is all, and the facade has it.
    const features = (length) => ({ statedFeatures: new Array(length).fill(0) });
    const all = invalid(() => codec.writeJpx(one(features(most - 2))));
    assert.ok(!all.message.includes("entries together"), all.message);
    refused(features(most - 1));
    // One short list that is named many times.
    let wide = new Array(1000).fill({ data: Uint8Array.of(1) });
    for (const _ of range(3)) {
      wide = new Array(100).fill(wide);
    }
    refused({ codestreamGroups: wide });
    // An array that says that it is longer than it is, and counts what is read.
    let reads = 0;
    const endless = new Proxy([], {
      get: (_, name) => (name === "length" ? 2 ** 32 - 1 : ((reads += 1), 36)),
    });
    refused({ statedFeatures: endless });
    assert.ok(reads <= most, `${reads} entries were read`);
    // 32 groups in one another are the most that there can be.
    const at = { x: 1, y: 1 };
    const nested = (depth) => {
      const group = range(depth).reduce((inner) => [inner], { data: grey(9) });
      const registered = { codestream: 0, resolution: at, offset: { x: 0, y: 0 } };
      const registration = { grid: at, codestreams: [registered] };
      return one({ codestreamGroups: [group], layerHeaders: [{ registration }] });
    };
    withFile(codec.writeJpx(nested(32)), (file) => assert.equal(file.info.codestreams, 2));
    assert.match(invalid(() => codec.writeJpx(nested(33))).message, /at most 32 groups/);
  },

  "the approximation of a colour is 1 unless it is said"() {
    const color = (given) => {
      const colorSpecifications = [{ method: "enumerated", space: GREY, ...given }];
      const file = codec.writeJpx(one({ defaultLayerHeader: { colorSpecifications } }));
      const read = withFile(file, (opened) => opened.layer(0).colorSpecifications[0]);
      return [read.precedence, read.approximation];
    };
    assert.deepEqual(color({}), [0, 1]);
    assert.deepEqual(color({ precedence: -3, approximation: 2 }), [-3, 2]);
  },

  "the facade's own refusals keep their kinds"() {
    for (const given of [
      { codestreams: [] },
      { statedFeatures: [1] },
      { layerHeaders: [{}, {}] },
      { codestreams: [{ data: grey(), pieces: [1] }] },
      { metadata: [{ kind: "label", text: "", parent: 0 }] },
      { metadata: [{ kind: "label", text: "", type: "asoc" }] },
      { defaultLayerHeader: {} },
      {
        baseline: true,
        defaultLayerHeader: enumerated(GREY),
        layerHeaders: [enumerated(GREY)],
      },
      {
        composition: {
          width: 0,
          height: 1,
          instructionSets: [{ instructions: [{}] }],
        },
      },
    ]) {
      const { name, message } = thrown(() => codec.writeJpx(one(given)));
      assert.match(name, /^Invalid(Argument|Input)Error$/, message);
    }
    const cut = grey().subarray(0, 60);
    const file = thrown(() => codec.writeJpx(one({ codestreams: [{ data: cut }] })));
    assert.equal(file.name, "InvalidInputError", file.message);
  },

  "the contents may call the package while they are read, and throw"() {
    const reading = (get) => Object.defineProperty(one(), "metadata", { enumerable: true, get });
    const nested = reading(() => void codec.writeJpx(one()));
    same(codec.writeJpx(nested), codec.writeJpx(one()));
    const cause = new Error("the caller's own");
    const throwing = reading(() => {
      throw cause;
    });
    assert.equal(thrown(() => codec.writeJpx(throwing)), cause);
    codec.writeJpx(one());
  },

  "the file is the caller's, and the contents stay theirs"() {
    const contents = one();
    const before = contents.codestreams[0].data.slice();
    const file = codec.writeJpx(contents);
    assert.ok(file.buffer !== codec.memory.buffer && file.byteOffset === 0);
    const copy = file.slice();
    // Which writes to the module's memory.
    codec.writeJpx(one({ codestreams: [{ data: grey(77) }] }));
    assert.deepEqual(file, copy);
    assert.deepEqual(contents.codestreams[0].data, before);
  },
});
