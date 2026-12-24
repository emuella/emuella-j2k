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
const film = fixture("movies/film.mj2");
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
const GREY_TRACK = { timescale: 25, color: "grayscale" };
const MONO_TRACK = {
  encoding: "twos_complement",
  channels: 1,
  bitsPerSample: 16,
  sampleRate: 8000,
};
const file = { color: "srgb" };
const sameEncode = (codec) =>
  assert.ok(
    Buffer.from(codec.encodeFile(picture, file, { componentTransform: true })).equals(
      large[0].bytes,
    ),
  );

const right = ({ planes }, { hash: expected }) => assert.equal(hash(planes), expected);

/** What a stopped module refuses, which is everything until it is replaced. */
const everyCall = (codec, decoder, jpx, frames, movie, writer) => [
  () => new codec.Decoder(small),
  () => new codec.JpxFile(presented),
  () => new codec.Mj2Movie(film),
  () => new codec.Mj2Writer({ timescale: 1 }),
  () => new codec.Decoder(damaged),
  () => codec.encode(grey),
  () => codec.encodeFile(grey, { color: "grayscale" }),
  () => codec.encodeRequirements(grey),
  () => codec.subBandGains({ splits: ["both"] }),
  () => codec.componentDepths(grey),
  () => codec.decorrelation(grey, [0], 1),
  () => codec.wrapCodestream(damaged, file),
  () => codec.writeJpx({}),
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
  ...(movie
    ? [
        () => movie.info,
        () => movie.track(1),
        () => movie.sample(1, 0),
        () => movie.sampleData(1, 0),
        () => movie.sampleAt(1, 0, 1),
        () => movie.decode(1, 0),
        () => movie.decodeRgba(1, 0),
        () => writer.addVideoTrack(GREY_TRACK),
        () => writer.addAudioTrack(MONO_TRACK),
        () => writer.writeFrame(1, [damaged], 1),
        () => writer.encodeFrame(1, grey, 1),
        () => writer.writeAudio(2, new Uint8Array(2)),
        () => writer.setEdits(1, []),
        () => writer.finish(),
      ]
    : []),
];

/** Read a movie, write a frame of `picture` and sound, and check both. */
function watch(codec) {
  const movie = new codec.Mj2Movie(film);
  const writer = new codec.Mj2Writer({ timescale: 25 });
  try {
    assert.equal(movie.info.tracks.length, 3);
    const { planes } = movie.decode(1, 0, { mode: "rendered" });
    const pixels = movie.decodeRgba(1, 0).data;
    assert.ok(planes[0].every((sample, at) => sample === pixels[4 * at]));
    const [video, audio] = [
      writer.addVideoTrack({ timescale: 25, color: "srgb" }),
      writer.addAudioTrack(MONO_TRACK),
    ];
    const parts = [
      writer.encodeFrame(video, picture, 1, { componentTransform: true }),
      writer.writeAudio(audio, new Uint8Array(640)),
    ];
    assert.throws(() => writer.encodeFrame(video, grey, 1));
    assert.throws(() => writer.writeFrame(video, [damaged], 1));
    writer.setEdits(video, [{ duration: 1, content: "media", time: 0 }]);
    parts.push(writer.finish());
    const written = new codec.Mj2Movie(Buffer.concat(parts));
    try {
      right(written.decode(video, 0), large[0].answer);
    } finally {
      written.free();
    }
  } finally {
    movie.free();
    writer.free();
  }
}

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
      watch(codec);
      assert.throws(() => new codec.Mj2Movie(film.slice(0, -300)));
      assert.throws(() => new codec.JpxFile(presented.slice(0, 300)));
      assert.throws(() => withDecoder(codec, damaged, (decoder) => decoder.decode()));
      assert.throws(() => new codec.Decoder(damaged.slice(0, 30)));
      sameEncode(codec);
      codec.encode(picture, {
        coding: { blockCoder: "high_throughput" },
        layers: { kind: "psnr_millidecibels", values: [40_000, null] },
        comments: ["one", new Uint8Array(5)],
      });
      const { array, offsets } = codec.decorrelation(picture, [0, 1, 2], 2);
      const stage = [{ inputs: [0, 1], outputs: [0, 1, 2], array, offsets }];
      const lossy = { quantization: { exponent: 16, mantissa: 0 } };
      codec.encode(picture, { ...lossy, part2: { componentStages: [stage] } });
      assert.throws(() => codec.encode(picture, { ...lossy, part2: { componentStages: [[{}]] } }));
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

  async "a movie may be far longer than what its writer holds"() {
    const codec = await load();
    const still = codec.encode(picture, { componentTransform: true });
    const writer = new codec.Mj2Writer({ timescale: 25 });
    const track = writer.addVideoTrack({ timescale: 25, color: "srgb" });
    const write = () => writer.writeFrame(track, [still], 1).length;
    let bytes = write();
    const before = codec.memory.buffer.byteLength;
    const frames = Math.ceil(2 ** 28 / still.length);
    for (let count = 1; count < frames; count += 1) {
      bytes += write();
    }
    const tables = writer.finish().length;
    const grown = codec.memory.buffer.byteLength - before;
    writer.free();
    console.log(`     ${bytes} bytes of ${frames} frames, ${tables} of tables, ${grown} of growth`);
    assert.ok(bytes > 2 ** 28 && grown <= 16 * PAGE);
  },

  async "a writer whose bytes were lost gives no more of them"() {
    const codec = await load();
    const writer = new codec.Mj2Writer({ timescale: 25 });
    const track = writer.addVideoTrack(GREY_TRACK);
    writer.encodeFrame(track, grey, 1);
    const { ArrayBuffer } = globalThis;
    let error;
    globalThis.ArrayBuffer = new Proxy(ArrayBuffer, {
      construct() {
        throw new RangeError("no memory for the test");
      },
    });
    try {
      error = thrown(() => writer.encodeFrame(track, grey, 1));
    } finally {
      globalThis.ArrayBuffer = ArrayBuffer;
    }
    assert.equal(error.name, "ResourceLimitError");
    for (const call of [() => writer.encodeFrame(track, grey, 1), () => writer.finish()]) {
      assert.match(assertThrows(call, "InvalidArgumentError").message, /which are lost$/);
    }
    writer.free();
    watch(codec);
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
    const film = (codec) => () => watch(codec);
    for (const spare of [0, 1, 2, 4, 8, 12, 16, 24, 32, 48, 64, 80, 96, 128, 160, 192, 256, 512]) {
      for (const use of [decode, layer, encode, film]) {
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
    // Nor for these numbers of 8 bytes.
    const dcOffsets = { kind: "float_64", values: Array.from({ length: 2 ** 18 }, () => 0) };
    const error = thrown(() => codec.encode(grey, { part2: { dcOffsets } }));
    assert.deepEqual([error.name, error.allocationFailed], ["ResourceLimitError", true]);
  },

  async "a panic stops the module and says so"() {
    const codec = await loadWithFaults();
    const decoder = new codec.Decoder(small);
    const jpx = new codec.JpxFile(presented);
    const frames = jpx.compose(1);
    frames.next();
    const movie = new codec.Mj2Movie(film);
    const writer = new codec.Mj2Writer({ timescale: 25 });
    writer.addVideoTrack(GREY_TRACK);
    writer.addAudioTrack(MONO_TRACK);
    const error = assertThrows(() => codec.panicForTest(), "InternalError");
    assert.match(error.message, /load a new instance: panicked at .*a panic for the test/s);
    assert.ok(error.cause instanceof WebAssembly.RuntimeError);
    for (const call of everyCall(codec, decoder, jpx, frames, movie, writer)) {
      assert.match(assertThrows(call, "InternalError").message, /load a new instance/);
    }
    for (const one of [decoder, frames, jpx, movie, writer]) {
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
