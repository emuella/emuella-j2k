// Writing Motion JPEG 2000 files through the package. The fixtures are what the
// facade writes of project-authored frames and sound (`movies.rs`), so the same
// calls here must give the same bytes.

import assert from "node:assert/strict";

import {
  answers,
  assertThrows,
  fileOptions,
  fixture,
  load,
  named,
  run,
  thrown,
  value,
} from "./support.mjs";

const codec = await load();
const invalid = (call) => assertThrows(call, "InvalidArgumentError");
const said = (call, message) => assert.equal(invalid(call).message, `invalid parameter ${message}`);
const same = (written, expected) => assert.ok(Buffer.from(written).equals(Buffer.from(expected)));

const [WIDTH, HEIGHT] = [24, 18];
const range = (count) => Array.from({ length: count }, (_, index) => index);

/** `frame_samples` and `sound` of the fixtures. */
function frameSamples(frame, component, width = WIDTH, height = HEIGHT) {
  const of = (x, y) => x * 7 + y * 5 + ((x * y) % 11) + frame * 40 + component * 70;
  return Uint8Array.from(range(width * height), (at) => of(at % width, Math.floor(at / width)));
}
const sound = (count) => Uint8Array.from(range(count * 2), (index) => (index * 29) % 256);
const whole = (frame, components) => ({
  width: WIDTH,
  height: HEIGHT,
  components: range(components).map((component) => frameSamples(frame, component)),
});

/** A writer whose calls keep the bytes that they give. */
class Movie {
  parts = [];

  constructor(options) {
    this.writer = new codec.Mj2Writer(options);
  }

  put(bytes) {
    assert.ok(bytes instanceof Uint8Array);
    this.parts.push(bytes);
    return bytes;
  }

  file() {
    this.put(this.writer.finish());
    this.writer.free();
    return Buffer.concat(this.parts);
  }
}

/** A file of one track of `images`, each shown for one unit. */
function oneTrack(video, images, options) {
  const movie = new Movie({ timescale: video.timescale });
  const track = movie.writer.addVideoTrack(video);
  assert.equal(track, 1);
  for (const image of images) {
    movie.put(movie.writer.encodeFrame(track, image, 1, options));
  }
  return movie.file();
}

const GREY = { timescale: 5, color: "grayscale" };
const FIELDS = {
  timescale: 25,
  color: "grayscale",
  fields: "bottom_first",
  originalFormat: "top_later",
  graphicsMode: "transparent",
  opcolor: [1, 2, 0xffff],
  pixelAspectRatio: { horizontalSpacing: 12, verticalSpacing: 11 },
  cleanAperture: {
    width: [20, 1],
    height: [31, 2],
    horizontalOffset: [-1, 2],
    verticalOffset: [3, 4],
  },
  displaySize: { width: 48 << 16, height: 0x12_8000 },
  matrix: [0, 0x1_0000, -0x1_0000, 0, 18 << 16, 0],
  layer: -3,
  inMovie: false,
};

/** Write `film.mj2`, with each frame from `write`. */
function film(write) {
  const movie = new Movie({ timescale: 600, creationTime: 3_000_000_000 });
  const { writer } = movie;
  const video = writer.addVideoTrack({ timescale: 24_000, color: "srgb" });
  const spoken = { language: "eng", alternateGroup: 1 };
  const mono = writer.addAudioTrack({
    encoding: "twos_complement",
    channels: 1,
    bitsPerSample: 16,
    sampleRate: 8000,
    ...spoken,
  });
  const stereo = writer.addAudioTrack({
    encoding: "offset_binary",
    channels: 2,
    bitsPerSample: 8,
    sampleRate: 11_025n,
    balance: -128,
    volume: 0x80,
    enabled: false,
    ...spoken,
  });
  assert.deepEqual([video, mono, stereo], [1, 2, 3]);
  const voice = sound(1000);
  for (const [frame, duration] of [1001, 1001, 2002].entries()) {
    movie.put(write(writer, video, frame, duration));
    movie.put(writer.writeAudio(mono, voice.subarray(frame * 800, (frame + 1) * 800)));
  }
  movie.put(writer.writeAudio(stereo, sound(700).buffer));
  writer.setEdits(video, [
    { duration: 60, content: "empty" },
    { duration: 50, content: "media", time: 1001 },
    { duration: 300n, content: "dwell", time: 500n },
  ]);
  return movie.file();
}

const size = ([width, height]) => ({ width, height });
const separate = ([horizontal, vertical]) => ({ horizontal, vertical });

/** The calls of `mj2.json`, which the Python binding makes too. */
const CALLS = {
  add_video_track(writer, { file, ...track }) {
    // A track has no options for the rest of a file.
    const { header: _, metadata: __, ...picture } = fileOptions(file);
    const options = { ...picture, ...named(track) };
    const { cleanAperture, displaySize, graphicsMode, pixelAspectRatio: ratio } = options;
    return writer.addVideoTrack({
      ...options,
      cleanAperture: cleanAperture && named(cleanAperture),
      displaySize: displaySize && size(displaySize),
      graphicsMode: { 0: "copy", 0x24: "transparent" }[graphicsMode],
      pixelAspectRatio: ratio && { horizontalSpacing: ratio[0], verticalSpacing: ratio[1] },
    });
  },
  add_audio_track: (writer, track) => writer.addAudioTrack(named(track)),
  write_frame: (writer, { track, codestreams, duration }) =>
    writer.writeFrame(track, codestreams.map(value), duration),
  encode_frame(writer, { track, image, levels, duration }) {
    const components = image.planes.map(({ samples, separation }) => ({
      samples: value(samples),
      separation: separate(separation),
    }));
    const coding = { decompositionLevels: levels };
    return writer.encodeFrame(track, { ...size(image.size), components }, duration, { coding });
  },
  write_audio: (writer, { track, samples }) => writer.writeAudio(track, value(samples)),
  set_edits(writer, { track, edits }) {
    const read = ({ duration, content: [content, time] }) => ({ duration, content, time });
    return writer.setEdits(track, edits.map(read));
  },
};

await run({
  "the calls of the other bindings write the same bytes"() {
    const { films } = answers("mj2.json");
    assert.equal(films.length, 5);
    const made = new Set();
    for (const { name, options, steps } of films) {
      const movie = new Movie(named(options));
      let tracks = 0;
      for (const [method, given] of steps) {
        const result = CALLS[method](movie.writer, given);
        made.add(method);
        if (method.startsWith("add_")) {
          tracks += 1;
          assert.equal(result, tracks);
        } else if (method === "set_edits") {
          assert.equal(result, undefined);
        } else {
          movie.put(result);
        }
      }
      same(movie.file(), fixture(`${name}.mj2`));
    }
    assert.equal(made.size, Object.keys(CALLS).length);
  },

  "frames, sound and edits make the file that the facade makes"() {
    same(
      film((writer, track, frame, duration) =>
        writer.encodeFrame(track, whole(frame, 3), duration),
      ),
      fixture("movies/film.mj2"),
    );
  },

  "frames that are coded already make it too"() {
    const movie = new codec.Mj2Movie(fixture("movies/film.mj2"));
    same(
      film((writer, track, frame, duration) =>
        // The frame's one box, whose header has eight bytes.
        writer.writeFrame(track, [movie.sampleData(1, frame).subarray(8)], duration),
      ),
      fixture("movies/film.mj2"),
    );
    movie.free();
  },

  "a sample entry has everything that is asked of it"() {
    same(oneTrack(FIELDS, [whole(0, 1), whole(1, 1)]), fixture("movies/fields.mj2"));
  },

  "what reading says can be written"() {
    const movie = new codec.Mj2Movie(fixture("movies/fields.mj2"));
    const { matrix, layer, width, height, timescale, media } = movie.track(1);
    const [{ fields, originalFormat, pixelAspectRatio, cleanAperture }] = media.descriptions;
    const { graphicsMode, opcolor } = media;
    const again = {
      ...{ timescale, color: "grayscale", fields, originalFormat, pixelAspectRatio },
      ...{ cleanAperture, graphicsMode, opcolor, displaySize: { width, height }, matrix, layer },
      inMovie: false,
    };
    same(oneTrack(again, [whole(0, 1), whole(1, 1)]), fixture("movies/fields.mj2"));
    movie.free();

    const edited = new codec.Mj2Movie(fixture("movies/film.mj2"));
    const { edits } = edited.track(1);
    edited.free();
    const copy = new Movie({ timescale: 600 });
    const track = copy.writer.addVideoTrack(GREY);
    copy.put(copy.writer.encodeFrame(track, whole(0, 1), 5000));
    copy.writer.setEdits(track, edits);
    const read = new codec.Mj2Movie(copy.file());
    assert.deepEqual(read.track(1).edits, edits);
    read.free();
  },

  "a palette, channels and a profile are those of a file"() {
    const entries = [
      [250, 10, 20, 255],
      [30, 240, 40, 200],
      [50, 60, 230, 100],
      [90, 80, 70, 0],
    ];
    const palette = {
      columns: range(4).map(() => ({ precision: 8 })),
      entries,
      mapping: range(4).map((column) => ({ component: 0, column })),
    };
    const channels = [
      ...range(3).map((channel) => ({ channel, kind: "color", association: channel + 1 })),
      { channel: 3, kind: "opacity", association: "image" },
    ];
    const indices = range(2).map((frame) => ({
      width: WIDTH,
      height: HEIGHT,
      data: frameSamples(frame, 0).map((sample) => sample % 4),
    }));
    same(
      oneTrack({ timescale: 10, color: "srgb", palette, channels }, indices),
      fixture("movies/palette.mj2"),
    );
    const profile = fixture("movies/profile.icc");
    const color = { kind: "restricted_icc", profile };
    same(oneTrack({ timescale: 5, color }, [whole(0, 1)]), fixture("movies/profile.mj2"));
  },

  "components of fewer samples and high throughput are taken"() {
    const images = range(2).map((frame) => ({
      width: WIDTH,
      height: HEIGHT,
      components: range(3).map((component) => {
        const separation = component === 0 ? 1 : 2;
        const size = [WIDTH / separation, HEIGHT / separation];
        return {
          samples: frameSamples(frame, component, ...size),
          separation: { horizontal: separation, vertical: separation },
        };
      }),
    }));
    same(
      oneTrack({ timescale: 30_000, color: "sycc" }, images, {
        coding: { blockCoder: "high_throughput" },
      }),
      fixture("movies/chroma.mj2"),
    );
  },

  "each call gives only what is new, as the caller's own"() {
    const writer = new codec.Mj2Writer({ timescale: 5 });
    const track = writer.addVideoTrack(GREY);
    const first = writer.encodeFrame(track, whole(0, 1), 1);
    const second = writer.encodeFrame(track, whole(0, 1), 1);
    // The start of the file comes with the first call.
    const type = (bytes, at) => String.fromCharCode(...bytes.subarray(at + 4, at + 8));
    assert.deepEqual([type(first, 0), type(first, 12)], ["jP  ", "ftyp"]);
    assert.equal(type(second, 0), "mdat");
    assert.ok(first.length > second.length && first.length < 3 * second.length);
    const kept = second.slice();
    const memory = codec.memory.buffer;
    assert.notEqual(second.buffer, memory);
    writer.encodeFrame(track, whole(1, 1), 1);
    assert.deepEqual(second, kept);
    writer.free();
  },

  "a refusal adds nothing, and the writer goes on"() {
    const movie = new Movie({ timescale: 25 });
    const { writer } = movie;
    const track = writer.addVideoTrack(FIELDS);
    const refusals = () => {
      const [one, other] = [whole(0, 1), whole(0, 3)].map((image) => codec.encode(image));
      for (const call of [
        () => writer.encodeFrame(track, whole(0, 3), 1),
        () => writer.encodeFrame(track, whole(0, 1), 0),
        () => writer.encodeFrame(track + 1, whole(0, 1), 1),
        () => writer.encodeFrame(track, { ...whole(0, 1), width: 23 }, 1),
        () => writer.encodeFrame(track, whole(0, 1), 1, { progression: "none" }),
        () => writer.writeFrame(track, [one], 1),
        () => writer.writeFrame(track, [], 1),
        () => writer.writeFrame(track, [one, one, one], 1),
        () => writer.writeFrame(track, [other, other], 1),
        () => writer.writeAudio(track, new Uint8Array(2)),
        () => writer.setEdits(track, [{ duration: 1, content: "media" }]),
        () => writer.addVideoTrack({ timescale: 0, color: "srgb" }),
      ]) {
        invalid(call);
      }
      assertThrows(() => writer.writeFrame(track, [new Uint8Array(9), one], 1), "InvalidInputError");
      assertThrows(
        () => writer.encodeFrame(track, whole(0, 1), 1, { maxWorkingBytes: 10 }),
        "ResourceLimitError",
      );
    };
    refusals();
    movie.put(writer.encodeFrame(track, whole(0, 1), 1));
    refusals();
    movie.put(writer.encodeFrame(track, whole(1, 1), 1));
    refusals();
    same(movie.file(), fixture("movies/fields.mj2"));
  },

  "nothing follows the end of the file"() {
    const writer = new codec.Mj2Writer({ timescale: 5 });
    const track = writer.addVideoTrack(GREY);
    writer.encodeFrame(track, whole(0, 1), 1);
    writer.finish();
    for (const call of [
      () => writer.finish(),
      () => writer.encodeFrame(track, whole(0, 1), 1),
      () => writer.writeFrame(track, [codec.encode(whole(0, 1))], 1),
      () => writer.addVideoTrack(GREY),
      () => writer.setEdits(track, []),
    ]) {
      said(call, "`writer`: the file is finished, and nothing can follow it");
    }
    writer.free();
  },

  "options are read as strictly as elsewhere"() {
    const start = { timescale: 5 };
    for (const options of [
      undefined,
      null,
      {},
      { timescale: "5" },
      { timescale: 2 ** 32 },
      { ...start, creationTime: -1 },
      { ...start, volume: 2 ** 15 },
      { ...start, volume: 0.5 },
      { ...start, matrix: [1, 0, 0, 1, 0] },
      { ...start, matrix: [1, 0, 0, 1, 0, 0, 0] },
      { ...start, matrix: [1, 0, 0, 1, 0, 2 ** 31] },
      { ...start, duration: 5 },
    ]) {
      invalid(() => new codec.Mj2Writer(options));
    }
    said(() => new codec.Mj2Writer({ timescale: 0 }), "`timescale`: a timescale must not be zero");
    const writer = new codec.Mj2Writer(start);
    const aperture = {
      width: [1, 1],
      height: [1, 1],
      horizontalOffset: [0, 1],
      verticalOffset: [0, 1],
    };
    for (const more of [
      { color: "red" },
      { color: null },
      { timescale: null },
      { fields: "top" },
      { originalFormat: "top_first" },
      { graphicsMode: "blend" },
      { opcolor: [0, 0, 0] },
      { graphicsMode: "transparent", opcolor: [0, 0] },
      { graphicsMode: "transparent", opcolor: [0, 0, 2 ** 16] },
      { graphicsMode: "copy", opcolor: [0, 0, 1] },
      { pixelAspectRatio: { horizontalSpacing: 1 } },
      { pixelAspectRatio: { horizontalSpacing: 0, verticalSpacing: 1 } },
      { cleanAperture: { ...aperture, width: [1] } },
      { cleanAperture: { ...aperture, width: [-1, 1] } },
      { cleanAperture: { ...aperture, verticalOffset: [0, -1] } },
      { cleanAperture: { ...aperture, verticalOffset: null } },
      { displaySize: { width: 0, height: 1 } },
      { displaySize: { width: 1 } },
      { layer: 2 ** 15 },
      { language: "en" },
      { language: "engl" },
      { language: "ENG" },
      { language: "é€n" },
      { language: 5 },
      { enabled: 1 },
      { alternateGroup: -(2 ** 15) - 1 },
      { rate: 1 },
    ]) {
      invalid(() => writer.addVideoTrack({ ...GREY, ...more }));
    }
    const mono = { encoding: "twos_complement", channels: 1, bitsPerSample: 16, sampleRate: 8000 };
    for (const more of [
      { encoding: "twos" },
      { encoding: null },
      { channels: 0 },
      { channels: 2 ** 16 },
      { sampleRate: 0 },
      { sampleRate: null },
      { balance: 257 },
      { volume: "loud" },
      { layer: 0 },
    ]) {
      invalid(() => writer.addAudioTrack({ ...mono, ...more }));
    }
    for (const more of [{ bitsPerSample: 24 }, { sampleRate: 96_000 }]) {
      assertThrows(() => writer.addAudioTrack({ ...mono, ...more }), "UnsupportedError", "container_box");
    }
    const track = writer.addAudioTrack(mono);
    assert.equal(track, 1);
    invalid(() => writer.writeAudio(track, new Uint8Array(3)));
    invalid(() => writer.writeAudio(track, [0, 0]));
    invalid(() => writer.encodeFrame(track, whole(0, 1), 1));
    for (const edits of [
      null,
      {},
      [{ duration: 1 }],
      [{ duration: 1, content: "other", time: 0 }],
      [{ duration: 1, content: "empty", time: 0 }],
      [{ duration: 1, content: "dwell", time: null }],
      [{ duration: -1, content: "empty" }],
    ]) {
      invalid(() => writer.setEdits(track, edits));
    }
    for (const codestreams of [null, new Uint8Array(5), [null], range(17).map(() => new Uint8Array(1))]) {
      thrown(() => writer.writeFrame(track, codestreams, 1));
      invalid(() => writer.writeFrame(track, codestreams, 1));
    }
    writer.free();
  },

  "a movie may be written while the options of a frame are read"() {
    const movie = new Movie({ timescale: 25 });
    const { writer } = movie;
    const track = writer.addVideoTrack(FIELDS);
    movie.put(
      writer.encodeFrame(track, whole(1, 1), 1, {
        get progression() {
          movie.put(writer.encodeFrame(track, whole(0, 1), 1));
          return null;
        },
      }),
    );
    same(movie.file(), fixture("movies/fields.mj2"));
  },
});
