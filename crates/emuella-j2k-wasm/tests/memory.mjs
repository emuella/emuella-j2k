// The module's memory: it does not grow over repeated calls, and a call that
// runs out of it, or panics, never leads to a wrong picture.

import assert from "node:assert/strict";

import {
  answers,
  assertThrows,
  fixture,
  hash,
  load,
  loadWithFaults,
  run,
  thrown,
  withDecoder,
} from "./support.mjs";

const PAGE = 65536;
const MOST_PAGES = 65536;
const large = answers("wasm.json").large.map(({ file, answer }) => ({
  bytes: fixture(file),
  answer,
}));
const small = fixture("container-premultiplied.jp2");
const presented = fixture("presented.jpx");
/** The first of the large files as a JPX file, whose colour is an exact one. */
const largeJpx = (() => {
  const still = Buffer.from(fixture("still.jpx"));
  const [start, end] = [still, Buffer.from(large[0].bytes)].map((bytes) => bytes.indexOf("jp2h"));
  const file = Buffer.concat([still.subarray(0, start - 4), large[0].bytes.subarray(end - 4)]);
  file[file.indexOf("colr") + 6] = 1;
  return file;
})();
const damaged = fixture("general-ht.j2k").slice(0, -40);

const width = 640;
const height = 480;
/** The first of the large images again, as samples to encode. */
const picture = withDecoder(await load(), large[0].bytes, (decoder) => ({
  width,
  height,
  components: decoder.decode().planes,
}));
const grey = { width: 4, height: 2, data: new Uint8Array(8) };
const file = { color: "srgb" };
const sameEncode = (codec) =>
  assert.ok(
    Buffer.from(codec.encodeFile(picture, file, { componentTransform: true })).equals(
      large[0].bytes,
    ),
  );

const right = ({ planes }, { hash: expected }) => assert.equal(hash(planes), expected);

/** What a stopped module refuses, which is everything until it is replaced. */
const everyCall = (codec, decoder, jpx, frames) => [
  () => new codec.Decoder(small),
  () => new codec.JpxFile(presented),
  () => new codec.Decoder(damaged),
  () => codec.encode(grey),
  () => codec.encodeFile(grey, { color: "grayscale" }),
  () => codec.encodeRequirements(grey),
  () => codec.wrapCodestream(damaged, file),
  () => codec.profileLimits({ name: "cinema_2k", frameRate: { frames: 24, seconds: 1 } }),
  ...(decoder
    ? [
        () => decoder.info,
        () => decoder.renderedShape(),
        () => decoder.describe(),
        () => decoder.decode(),
        () => decoder.decodeRgba(),
      ]
    : []),
  ...(jpx
    ? [
        () => jpx.info,
        () => jpx.departures,
        () => jpx.codestream(0),
        () => jpx.layer(0),
        () => jpx.instructions(0),
        () => jpx.metadata(),
        () => jpx.entities(0),
        () => jpx.readCodestream(0),
        () => jpx.decodeLayer(0),
        () => jpx.decodeLayerRgba(0),
        () => jpx.compose(),
        () => frames.next(),
        () => frames.nextRgba(),
        () => frames.return(),
      ]
    : []),
];

/** Run `use` with a JPX file of `bytes` and free it. */
function withJpx(codec, bytes, use) {
  const file = new codec.JpxFile(bytes);
  try {
    return use(file);
  } finally {
    file.free();
  }
}

await run({
  async "memory does not grow over repeated calls"() {
    const codec = await load();
    const round = () => {
      for (const { bytes, answer } of large) {
        withDecoder(codec, bytes, (decoder) => {
          right(decoder.decode(), answer);
          decoder.decode({ mode: "rendered", reduce: 2 });
          decoder.decodeRgba({ region: { x: 100, y: 100, width: 300, height: 200 } });
          assert.throws(() => decoder.decode({ maxOutputSamples: 1 }));
          assert.throws(() => decoder.decode({ unknown: 1 }));
        });
      }
      withDecoder(codec, small, (decoder) => {
        decoder.decodeRgba();
        assert.equal(decoder.info.format, "jp2");
      });
      withJpx(codec, largeJpx, (jpx) => {
        right(jpx.decodeLayer(0), large[0].answer);
        jpx.decodeLayerRgba(0);
        jpx.readCodestream(0);
        assert.throws(() => jpx.decodeLayer(0, { maxOutputSamples: 1 }));
      });
      withJpx(codec, presented, (jpx) => {
        assert.ok(jpx.info.departures.length === 0 && jpx.metadata().length > 0);
        // To the end, to an error, as pixels, left early, and dropped halfway:
        // the loops' own iterators are never freed, only ended.
        assert.equal([...jpx.compose(1)].length, 7);
        assert.throws(() => [...jpx.compose(2)]);
        for (const _ of jpx.compose(1)) {
          break;
        }
        const frames = jpx.compose(1);
        frames.nextRgba();
        frames.free();
      });
      assert.throws(() => new codec.JpxFile(presented.slice(0, 300)));
      assert.throws(() => withDecoder(codec, damaged, (decoder) => decoder.decode()));
      assert.throws(() => new codec.Decoder(damaged.slice(0, 30)));
      sameEncode(codec);
      codec.encode(picture, {
        coding: { blockCoder: "high_throughput" },
        layers: { kind: "psnr_millidecibels", values: [40_000, null] },
        comments: ["one", new Uint8Array(5)],
      });
      codec.encodeRequirements(picture);
      assert.throws(() => codec.encode(picture, { maxOutputBytes: 1000 }));
      assert.throws(() => codec.encode(picture, { maxWorkingBytes: 1000 }));
      assert.throws(() => codec.encode(picture, { comments: ["one", 5] }));
      assert.throws(() => codec.encodeFile(picture, { ...file, metadata: [{ kind: "xml" }] }));
      assert.throws(() => codec.encodeFile(picture, { color: "grayscale" }));
    };
    round();
    round();
    const warm = codec.memory.buffer.byteLength;
    for (let count = 0; count < 40; count += 1) {
      round();
    }
    assert.equal(codec.memory.buffer.byteLength, warm);
    console.log(`     ${warm} bytes for images of ${width * height * 3} samples`);
  },

  async "a call that runs out of memory gives no wrong picture"() {
    const { bytes, answer } = large[0];
    const canvas = withDecoder(await load(), small, (decoder) => decoder.decodeRgba());
    const encoded = (await load()).encode(grey);
    const outcomes = new Map();
    /** How `use` ends. It passes any decoder that it makes to `keep`. */
    const attempt = (codec, use) => {
      let decoder;
      let outcome = "right";
      try {
        use((made) => (decoder = made));
      } catch (error) {
        outcome = error.name;
        if (outcome === "InternalError" || error instanceof WebAssembly.RuntimeError) {
          // The engine's own error emerges when no memory is left to wrap it.
          assert.ok((error.cause ?? error) instanceof WebAssembly.RuntimeError);
          for (const call of everyCall(codec, decoder)) {
            const later = thrown(call);
            assert.ok(later.name === "InternalError" || later instanceof WebAssembly.RuntimeError);
          }
          outcome = "stopped";
        } else {
          assert.equal(outcome, "ResourceLimitError", error.stack);
          assert.equal(error.allocationFailed, true, error.stack);
        }
      }
      decoder?.free();
      outcomes.set(outcome, 1 + (outcomes.get(outcome) ?? 0));
      return outcome;
    };
    const decode = (codec) => (keep) => right(keep(new codec.Decoder(bytes)).decode(), answer);
    const layer = (codec) => () =>
      withJpx(codec, largeJpx, (jpx) => right(jpx.decodeLayer(0), answer));
    const encode = (codec) => () => sameEncode(codec);
    for (const spare of [0, 1, 2, 4, 8, 12, 16, 24, 32, 48, 64, 80, 96, 128, 160, 192, 256, 512]) {
      for (const use of [decode, layer, encode]) {
        const codec = await load();
        const { memory } = codec;
        memory.grow(MOST_PAGES - memory.buffer.byteLength / PAGE - spare);
        if (attempt(codec, use(codec)) !== "stopped") {
          // A refusal leaves a module that is still right.
          attempt(codec, (keep) =>
            assert.deepEqual(keep(new codec.Decoder(small)).decodeRgba(), canvas),
          );
          attempt(codec, () => assert.deepEqual(codec.encode(grey), encoded));
        }
      }
    }
    console.log(`     outcomes: ${JSON.stringify(Object.fromEntries(outcomes))}`);
    for (const outcome of ["right", "stopped", "ResourceLimitError"]) {
      assert.ok(outcomes.has(outcome), outcome);
    }
  },

  async "storage is told from a limit, an overflow and damage"() {
    const kinds = (codec, data, options) => {
      const { name, allocationFailed } = thrown(() =>
        withDecoder(codec, data, (decoder) => decoder.decode(options)),
      );
      return [name, allocationFailed];
    };
    const codec = await load();
    const { bytes } = large[0];
    assert.deepEqual(kinds(codec, bytes, { maxOutputSamples: 1 }), ["ResourceLimitError", false]);
    assert.deepEqual(kinds(codec, damaged), ["InvalidInputError", undefined]);
    // An image of 2^64 tiles or so, which no count of the codec can hold.
    const vast = codec.encode(grey);
    const size = new DataView(vast.buffer, vast.byteOffset);
    for (const [place, value] of [[8, 2 ** 32 - 1], [12, 2 ** 32 - 1], [24, 1], [28, 1]]) {
      size.setUint32(place, value);
    }
    assert.deepEqual(kinds(codec, vast), ["InvalidInputError", undefined]);

    // The same good file as above, with room for its input but not its picture.
    const { memory } = codec;
    memory.grow(MOST_PAGES - memory.buffer.byteLength / PAGE - 16);
    assert.deepEqual(kinds(codec, bytes), ["ResourceLimitError", true]);
  },

  async "a panic stops the module and says so"() {
    const codec = await loadWithFaults();
    const decoder = new codec.Decoder(small);
    const jpx = new codec.JpxFile(presented);
    const frames = jpx.compose(1);
    frames.next();
    const error = assertThrows(() => codec.panicForTest(), "InternalError");
    assert.match(error.message, /load a new instance: panicked at .*a panic for the test/s);
    assert.ok(error.cause instanceof WebAssembly.RuntimeError);
    for (const call of everyCall(codec, decoder, jpx, frames)) {
      assert.match(assertThrows(call, "InternalError").message, /load a new instance/);
    }
    for (const one of [decoder, frames, jpx]) {
      one.free();
    }
    const next = await load();
    withDecoder(next, large[0].bytes, (other) => right(other.decode(), large[0].answer));
    sameEncode(next);
  },

  async "the package itself has no fault to inject"() {
    assert.equal((await load()).panicForTest, undefined);
  },
});
