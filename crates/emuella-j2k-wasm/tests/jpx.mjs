// JPX files through the package. The files are project-authored, and the
// facade's answers for each are in `jpx.json`: `examples/support/jpx_answers.rs`
// of the test support says how.

import assert from "node:assert/strict";

import {
  answers,
  assertThrows,
  camel,
  fixture,
  load,
  nativePlanes,
  renamed,
  run,
  thrown,
  withDecoder,
} from "./support.mjs";

const codec = await load();
const fixtures = answers("jpx.json").fixtures;
const named = Object.fromEntries(fixtures.map((one) => [one.name, one]));
const data = (name) => fixture(`${name}.jpx`);

const RULES = [
  "minor_version",
  "requirements_after_file_type",
  "fragments_listed",
  "baseline_fragment_order",
  "baseline_header_position",
  "cross_reference_place",
  "extension_metadata_place",
];

/** Run `use` with a file of these bytes and free it. */
function withFile(bytes, use, options) {
  const file = new codec.JpxFile(bytes, options);
  try {
    return use(file);
  } finally {
    file.free();
  }
}

function each(use) {
  for (const answer of fixtures) {
    try {
      withFile(data(answer.name), (file) => use(answer, file));
    } catch (error) {
      error.message = `${answer.name}: ${error.message}`;
      throw error;
    }
  }
}

// The answers have the shape of the Python binding's: tuples where the package
// has objects, and all bytes as bytes.

const unhex = ({ bytes }) => new Uint8Array(Buffer.from(bytes, "hex"));
const letters = ({ bytes }) => Buffer.from(bytes, "hex").toString("latin1");
const point = ([x, y]) => ({ x, y });
const orNull = (value, spell) => (value === null ? null : spell(value));

/** `spell` for the properties that need it, and the plain rest renamed. */
function spelt(value, spell = {}) {
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => {
      const name = camel(key);
      if (spell[name]) {
        return [name, orNull(item, spell[name])];
      }
      return [name, item?.bytes === undefined ? renamed(item) : unhex(item)];
    }),
  );
}

const listOf = (spell) => (list) => list.map(spell);
const masked = { mask: BigInt };
const fileInfo = (info) =>
  spelt(info, {
    brand: letters,
    compatibleBrands: listOf(letters),
    requirements: (one) =>
      spelt(one, {
        fullyUnderstand: BigInt,
        display: BigInt,
        standard: listOf((item) => spelt(item, masked)),
        vendor: listOf((item) => spelt(item, masked)),
      }),
    extensions: listOf((one) =>
      spelt(one, {
        groups: listOf((group) =>
          spelt(group, { layerHeaders: ([start, end]) => ({ start, end }) }),
        ),
      }),
    ),
  });
const codestreamInfo = (info) =>
  spelt(info, {
    palette: spelt,
    componentMapping: listOf((source) => {
      const [component, column = null] = [source].flat();
      return { component, column };
    }),
  });
const layerInfo = (info) =>
  spelt(info, {
    colorSpecifications: listOf((one) => spelt(one)),
    opacity: (one) => spelt(one),
    registration: (one) =>
      spelt(one, {
        grid: point,
        codestreams: listOf((item) => spelt(item, { resolution: point, offset: point })),
      }),
  });
const instruction = (one) =>
  spelt(one, {
    offset: point,
    size: ([width, height]) => ({ width, height }),
    crop: ([x, y, width, height]) => ({ x, y, width, height }),
  });
const entity = ([kind, index]) => (index === undefined ? { kind } : { kind, index });
const PLACES = {
  codestream_header: ["codestream"],
  fragment_table: ["codestream"],
  layer_header: ["layer"],
  layer_extension: ["extension"],
  extension_codestream_header: ["extension", "header"],
  extension_layer_header: ["extension", "header"],
};
const CONTENTS = {
  number_list: (numbers) => ({ numbers: numbers.map(entity) }),
  label: (text) => ({ text }),
  identified: (id, contents) => ({ id: unhex(id), data: unhex(contents) }),
  contents: (contents) => ({ data: unhex(contents) }),
};
function metadataBox({ place: [place, ...numbers], parent, type, box: [kind, ...contents] }) {
  const which = numbers.map((number, index) => [PLACES[place][index], number]);
  return {
    place: { in: place, ...Object.fromEntries(which) },
    parent,
    type: letters(type),
    kind,
    ...CONTENTS[kind]?.(...contents),
  };
}

/** Whether `answer` is a refusal, which `call` then makes too. */
function refused(answer, call) {
  if (!answer.error) {
    return false;
  }
  assertThrows(call, answer.error.exception, answer.error.feature ?? undefined);
  return true;
}

function assertImage(image, answer) {
  const { width, height, colorModel, components, planes } = image;
  assert.deepEqual(
    { width, height, colorModel },
    { width: answer.width, height: answer.height, colorModel: answer.color_model },
  );
  assert.deepEqual(components, renamed(answer.components));
  assert.deepEqual(planes.map((plane) => Array.from(plane)), nativePlanes(answer));
  planes.forEach((plane, index) => {
    assert.equal(plane.constructor.name, components[index].arrayType);
  });
}

/** Canvas pixels worked out from planes of 8 bits or fewer. */
function canvas({ width, height, colorModel, components, planes }) {
  const channels = { grayscale: [0, 0, 0], rgb: [0, 1, 2], rgba: [0, 1, 2, 3] }[colorModel];
  const level = (channel, at) => {
    const most = 2 ** components[channel].precision - 1;
    return Math.floor((2 * 255 * planes[channel][at] + most) / (2 * most));
  };
  const pixels = Array.from({ length: width * height }, (_, at) => [
    ...channels.map((channel) => level(channel, at)),
    ...(channels.length === 3 ? [255] : []),
  ]);
  return { width, height, data: Uint8ClampedArray.from(pixels.flat()) };
}

const REFUSALS = [
  "InvalidInputError",
  "UnsupportedError",
  "ResourceLimitError",
  "InvalidArgumentError",
];

/** Everything that a file gives, each part of which can be refused. */
function use(bytes) {
  const attempt = (call) => {
    try {
      call();
      return true;
    } catch (error) {
      assert.ok(REFUSALS.includes(error.name), error.stack);
      return false;
    }
  };
  const limits = { maxOutputSamples: 2 ** 16 };
  return attempt(() =>
    withFile(
      bytes,
      (file) => {
        const { codestreams, layerCount } = file.info;
        file.metadata();
        for (let index = 0; index < Math.min(codestreams, 3); index += 1) {
          file.codestream(index);
          attempt(() => file.readCodestream(index));
        }
        for (let index = 0; index < Math.min(layerCount, 2); index += 1) {
          file.layer(index);
          attempt(() => file.decodeLayer(index, limits));
        }
        attempt(() => {
          const frames = file.compose(0, { ...limits, maxFrameSamples: 2 ** 16 });
          try {
            for (let count = 0; count < 3 && !frames.next().done; count += 1);
          } finally {
            frames.free();
          }
        });
      },
      { maxBoxes: 1024, maxBytes: 2 ** 20 },
    ),
  );
}

await run({
  "files are described"() {
    each(({ info }, file) => {
      assert.deepEqual(file.info, fileInfo(info));
      assert.deepEqual(file.departures, file.info.departures);
    });
  },

  "codestreams are described and read"() {
    each(({ info, codestreams }, file) => {
      assert.equal(info.codestreams, codestreams.length);
      codestreams.forEach((answer, index) => {
        assert.deepEqual(file.codestream(index), codestreamInfo(answer.info));
        const read = () => file.readCodestream(index);
        if (!refused(answer.bytes, read)) {
          assert.deepEqual(read(), unhex(answer.bytes));
        }
      });
    });
  },

  "layers are described and rendered"() {
    each(({ info, layers }, file) => {
      assert.equal(info.layer_count, layers.length);
      layers.forEach((answer, index) => {
        assert.deepEqual(file.layer(index), layerInfo(answer.info));
        const decode = () => file.decodeLayer(index);
        if (refused(answer.decode, decode)) {
          refused(answer.decode, () => file.decodeLayerRgba(index));
          return;
        }
        assertImage(decode(), answer.decode);
        if (answer.decode.color_model === "cmyk") {
          assertThrows(() => file.decodeLayerRgba(index), "UnsupportedError", "color_model");
        } else {
          assert.deepEqual(file.decodeLayerRgba(index), canvas(decode()));
        }
      });
    });
  },

  "instructions are listed"() {
    each(({ instructions }, file) => {
      for (const { set, extension, group, instructions: list } of instructions) {
        const expected = list.map(instruction);
        const place = { extension, group };
        assert.deepEqual(file.instructions(set, place), expected);
        for (let start = 0; start < list.length + 2; start += 1) {
          for (const count of [0, 1, 2 ** 32 - 1]) {
            assert.deepEqual(
              file.instructions(set, { ...place, start, count }),
              expected.slice(start, start + count),
            );
          }
        }
      }
    });
  },

  "metadata is listed"() {
    each(({ metadata }, file) => {
      assert.deepEqual(
        file.metadata(),
        metadata.map(({ box }) => metadataBox(box)),
      );
      metadata.forEach(({ entities }, index) => {
        const expected = entities.map((list) => orNull(list, listOf(entity)));
        assert.deepEqual([0, 1n, 2].map((one) => file.entities(index, one)), expected);
        assert.deepEqual(file.entities(index), expected[0]);
      });
      assert.equal(file.entities(metadata.length), null);
    });
  },

  "threads are composed"() {
    each(({ threads }, file) => {
      threads.forEach((answer, thread) => {
        if (refused(answer, () => file.compose(thread))) {
          return;
        }
        const planar = file.compose(thread);
        const pixels = file.compose(thread);
        for (const expected of answer.frames) {
          if (refused(expected, () => planar.next())) {
            refused(expected, () => pixels.nextRgba());
            continue;
          }
          const { duration, start } = expected;
          const { done, value } = planar.next();
          assert.equal(done, false);
          assert.deepEqual([value.duration, value.start], [duration, start]);
          assertImage(value.image, expected.image);
          assert.deepEqual(pixels.nextRgba(), {
            done: false,
            value: { image: canvas(value.image), duration, start },
          });
        }
        if (answer.ended) {
          // Also after a refusal, and for good.
          const end = { done: true, value: undefined };
          for (const frames of [planar, planar, pixels]) {
            assert.deepEqual(frames.next(), end);
            assert.deepEqual(frames.nextRgba(), end);
            assert.deepEqual([...frames], []);
          }
        }
        planar.free();
        pixels.free();
      });
    });
  },

  "the files have what the tests are for"() {
    const rules = fixtures.flatMap(({ info }) => info.departures.map(({ rule }) => rule));
    assert.deepEqual(new Set(rules), new Set(RULES));
    const layers = fixtures.flatMap((one) => one.layers);
    const colours = layers.flatMap(({ info }) => info.color_specifications);
    assert.equal(new Set(colours.map(({ method }) => method)).size, 5);
    assert.ok(layers.some(({ decode }) => decode.error));
    // A refusal after pictures, and a picture that waits.
    const frames = named.presented.threads.flatMap((thread) => thread.frames ?? []);
    assert.ok(frames.some(({ error }) => error));
    assert.ok(frames.some(({ duration }) => duration === null));
  },

  "a file that breaks a rule has the samples of one that does not"() {
    for (const [broken, whole] of [
      ["baseline_header_position", "still"],
      ["baseline_fragment_order", "pieces"],
      ["minor_version", "still"],
      ["requirements_after_file_type", "still"],
    ]) {
      const [one, other] = [broken, whole].map((name) =>
        withFile(data(name), (file) => {
          assert.equal(file.departures.length > 0, name === broken);
          return file.decodeLayer(0);
        }),
      );
      assert.deepEqual(one, other);
    }
  },

  "a reader of JP2 files gives no list"() {
    // The caller chooses the reader of a file that is of both formats.
    const bytes = data("minor_version");
    const image = withDecoder(codec, bytes, (decoder) => {
      assert.equal(decoder.info.format, "jp2");
      assert.ok(!("departures" in decoder.info));
      return decoder.decode({ mode: "rendered" });
    });
    withFile(bytes, (file) => {
      assert.deepEqual(file.departures.map(({ rule }) => rule), ["minor_version"]);
      assert.deepEqual(file.decodeLayer(0), image);
    });
  },

  "a codestream is decoded by itself"() {
    const codestream = withFile(data("still"), (file) => file.readCodestream(0));
    const { planes } = withDecoder(codec, codestream, (decoder) => decoder.decode());
    planes.forEach((plane, component) => {
      plane.forEach((sample, at) => {
        assert.equal(sample, 40 * component + 17 * (at % 5) + 30 * Math.floor(at / 5));
      });
    });
  },

  "a number beyond the last is refused"() {
    withFile(data("presented"), (file) => {
      for (const call of [
        () => file.codestream(9),
        () => file.readCodestream(9),
        () => file.layer(9),
        () => file.decodeLayer(9),
        () => file.decodeLayerRgba(9),
        () => file.instructions(4),
        () => file.instructions(0, { extension: 2, group: 0 }),
        () => file.instructions(0, { extension: 0, group: 2 }),
        () => file.instructions(1, { extension: 0, group: 0 }),
        () => file.instructions(0, { extension: 0 }),
        () => file.instructions(0, { group: 0 }),
        () => file.compose(3),
      ]) {
        assertThrows(call, "InvalidArgumentError");
      }
    });
    withFile(data("still"), (file) => {
      assertThrows(() => file.instructions(0), "InvalidArgumentError");
    });
  },

  "arguments are checked, not converted"() {
    withFile(data("presented"), (file) => {
      const numbered = [
        "codestream",
        "readCodestream",
        "layer",
        "decodeLayer",
        "decodeLayerRgba",
        "instructions",
        "entities",
      ];
      const wrong = [-1, 0.5, NaN, Infinity, 2 ** 32, 2n ** 32n, 2 ** 53, -1n, "0", true, {}, [0]];
      for (const value of wrong) {
        const calls = [
          ...numbered.map((name) => () => file[name](value)),
          () => file.entities(0, value),
          () => file.compose(value),
          ...["extension", "group", "start", "count"].map((name) => () =>
            file.instructions(0, { extension: 0, group: 0, [name]: value }),
          ),
        ];
        for (const call of calls) {
          const { message } = assertThrows(call, "InvalidArgumentError");
          assert.match(message, /must be an integer from 0 to 2\^32 - 1/);
        }
      }
      for (const name of numbered) {
        for (const value of [undefined, null]) {
          assertThrows(() => file[name](value), "InvalidArgumentError");
        }
      }
      for (const options of [5, [], { maxThreads: 1 }, { reduce: 1 }, { maxOutputSamples: -1 }]) {
        for (const call of [
          () => new codec.JpxFile(data("still"), options),
          () => file.instructions(0, options),
          () => file.decodeLayer(0, options),
          () => file.decodeLayerRgba(0, options),
          () => file.compose(0, options),
        ]) {
          assertThrows(call, "InvalidArgumentError");
        }
      }
      // A default is that of an absent option.
      const [first] = [...file.compose()];
      for (const [thread, options] of [
        [null, null],
        [0n, { maxFrameSamples: null }],
      ]) {
        assert.deepEqual([...file.compose(thread, options)][0], first);
      }
    });
  },

  "limits are kept"() {
    const limit = (call) => assertThrows(call, "ResourceLimitError");
    limit(() => new codec.JpxFile(data("presented"), { maxBoxes: 8 }));
    withFile(
      data("pieces"),
      (file) => {
        limit(() => file.readCodestream(0));
        limit(() => file.decodeLayer(0));
      },
      { maxBytes: 40n },
    );
    withFile(data("presented"), (file) => {
      limit(() => file.decodeLayer(0, { maxOutputSamples: 5 }));
      for (const options of [
        { maxFrameInstructions: 1 },
        { maxFrameSamples: 10 },
        { maxHeldSamples: 5 },
        { maxOutputSamples: 5 },
      ]) {
        limit(() => [...file.compose(0, options)]);
      }
    });
  },

  "the ICC options are those of the decoder"() {
    const calls = [
      (file, options) => file.decodeLayer(0, options),
      (file, options) => [...file.compose(0, options)],
    ];
    for (const call of calls) {
      withFile(data("presented"), (file) => {
        assertThrows(() => call(file, { anyIccProfile: "colorful" }), "InvalidArgumentError");
        assertThrows(() => call(file, { iccBlackPointCompensation: 1 }), "InvalidArgumentError");
        // They change nothing of a layer without such a profile.
        assert.deepEqual(call(file, { anyIccProfile: "perceptual" }), call(file));
      });
    }
    // The same profile of the restricted method, and then of any.
    const bytes = data("described");
    const expected = withFile(bytes, (file) => file.decodeLayer(2));
    const at = Buffer.from(bytes).indexOf("colr\x02", 0, "latin1");
    bytes[at + 4] = 3;
    withFile(bytes, (file) => {
      assert.deepEqual(
        file.layer(2).colorSpecifications.map(({ method }) => method),
        ["any_icc", "any_icc"],
      );
      assertThrows(() => file.decodeLayer(2), "UnsupportedError", "color_model");
      const options = { anyIccProfile: "media_relative_colorimetric" };
      assert.deepEqual(file.decodeLayer(2, options), expected);
      assert.deepEqual(file.decodeLayerRgba(2, options), canvas(expected));
    });
  },

  "an exception of the caller's own passes through"() {
    const mine = new RangeError("mine");
    const raise = () => {
      throw mine;
    };
    withFile(data("presented"), (file) => {
      const raising = (name) => ({ get [name]() { return raise(); } });
      for (const call of [
        () => new codec.JpxFile(data("still"), raising("maxBoxes")),
        () => file.instructions(0, raising("start")),
        () => file.decodeLayer(0, raising("maxOutputSamples")),
        () => file.compose(0, raising("maxFrameSamples")),
      ]) {
        assert.equal(thrown(call), mine);
      }
      // Options may also use the file while they are read.
      const layer = file.decodeLayer(0);
      const options = {
        get maxOutputSamples() {
          assert.deepEqual(file.decodeLayer(0), layer);
          return null;
        },
      };
      assert.deepEqual(file.decodeLayer(0, options), layer);
    });
  },

  "a file that is no JPX file is refused"() {
    const picture = { width: 8, height: 8, data: new Uint8Array(64) };
    for (const bytes of [
      new Uint8Array(0),
      codec.encode(picture),
      codec.encodeFile(picture, { color: "grayscale" }),
    ]) {
      assert.ok(REFUSALS.includes(thrown(() => new codec.JpxFile(bytes)).name));
    }
    for (const value of [undefined, null, "a path", 5, {}]) {
      assertThrows(() => new codec.JpxFile(value), "InvalidArgumentError");
    }
  },

  "the pictures outlive the file"() {
    const file = new codec.JpxFile(data("presented"));
    const frames = file.compose(1);
    const first = frames.next().value;
    file.free();
    const rest = [...frames];
    frames.free();
    const expected = named.presented.threads[1].frames;
    assert.equal(rest.length, expected.length - 1);
    [first, ...rest].forEach(({ image }, index) => assertImage(image, expected[index].image));
  },

  "a loop takes the pictures of its iterator, and ends them when it is left"() {
    withFile(data("presented"), (file) => {
      const starts = [...file.compose(1)].map(({ start }) => start);
      const frames = file.compose(1);
      assert.equal(frames.next().value.start, starts[0]);
      for (const { start } of frames) {
        assert.equal(start, starts[1]);
        break;
      }
      assert.deepEqual(frames.next(), { done: true, value: undefined });
      frames.free();

      // Two of one file do not know of each other.
      const [one, other] = [file.compose(1), file.compose(1)];
      one.next();
      assert.equal(other.next().value.start, starts[0]);
      assert.deepEqual(one.return(), { done: true, value: undefined });
      assert.equal(other.next().value.start, starts[1]);
      assert.equal(one.next().done, true);
      one.free();
      other.free();
    });
  },

  "nothing that the caller has is shared with the file"() {
    const bytes = data("still");
    withFile(bytes, (file) => {
      const [info, image] = [file.info, file.decodeLayer(0)];
      bytes.fill(0);
      const kept = file.readCodestream(0);
      kept.fill(0);
      file.info.departures.push("one");
      file.decodeLayer(0).planes[0].fill(9);
      assert.deepEqual(file.info, info);
      assert.deepEqual(file.decodeLayer(0), image);
    });
  },

  "every truncation has an answer"() {
    for (const name of ["described", "presented"]) {
      const bytes = data(name);
      for (let length = 0; length < bytes.length; length += 3) {
        use(bytes.subarray(0, length));
      }
      assertThrows(() => new codec.JpxFile(bytes.subarray(0, -1)), "InvalidInputError");
    }
  },

  "every changed byte has an answer"() {
    // In the boxes, and here and there in the codestreams.
    let read = 0;
    for (const name of ["described", "presented", "pieces"]) {
      const bytes = data(name);
      for (let at = 0; at < bytes.length; at += name === "pieces" ? 5 : 7) {
        for (const change of [0x01, 0x80, 0xff]) {
          const changed = bytes.slice();
          changed[at] ^= change;
          read += use(changed);
        }
      }
    }
    assert.ok(read > 0);
  },
});
