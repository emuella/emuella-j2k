// Motion JPEG 2000 files through the package, against what the native facade
// says of the same files (`movie_answers.rs`), and against the description that
// the command line's tests have of them.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { answers, assertThrows, fixture, hash, load, renamed, run, thrown } from "./support.mjs";

const codec = await load();
const { maxOutputSamples, movies: files, damaged } = answers("movies.json");
const movies = files.filter(({ tracks }) => tracks);
const invalid = (call) => assertThrows(call, "InvalidArgumentError");
const NO_TRACK = "the movie has no track of this number";

function withMovie(bytes, use) {
  const movie = new codec.Mj2Movie(bytes);
  try {
    return use(movie);
  } finally {
    movie.free();
  }
}

const refused = ({ name, feature = null, message }) => ({ error: name, feature, message });

const same = (given, expected) => {
  assert.ok(given instanceof Uint8Array);
  assert.ok(Buffer.from(given).equals(Buffer.from(expected)));
};

/** What `call` gives, as the answers have it. */
function outcome(call, describe) {
  let given;
  const error = (() => {
    try {
      given = call();
      return null;
    } catch (error) {
      return error;
    }
  })();
  return error ? refused(error) : given && describe(given);
}

const decoded = ({ width, height, colorModel, components, planes }) => ({
  width,
  height,
  colorModel,
  components: components.map((one) => [one.precision, one.signed, one.width, one.height]),
  hash: hash(planes),
});

/** `info --json` of the command line, with bytes only counted. */
const described = readFileSync(
  join(import.meta.dirname, "../../emuella-j2k-cli/tests/movies/described.json"),
  "utf8",
)
  .replaceAll("SIZE", "0")
  .split(/(?<=^\})\n(?=\{)/m)
  .map((text) => renamed(JSON.parse(text)));

const counted = (value) =>
  JSON.parse(
    JSON.stringify(value, (key, item) => (item instanceof Uint8Array ? item.length : item)),
    function (key, item) {
      for (const name of ["jp2Header", "prefix"]) {
        if (item && Object.hasOwn(item, name)) {
          item[`${name}Bytes`] = item[name];
          delete item[name];
        }
      }
      return item;
    },
  );

await run({
  "a movie is described as the command line describes it"() {
    assert.equal(described.length, 3);
    for (const [index, name] of ["film", "fields", "unread"].entries()) {
      withMovie(fixture(`movies/${name}.mj2`), (movie) => {
        const { format, bytes, ...expected } = described[index];
        assert.equal(format, "mj2");
        assert.deepEqual(counted(movie.info), expected, name);
        for (const track of movie.info.tracks) {
          assert.deepEqual(movie.track(track.id), track);
        }
      });
    }
  },

  "a frame's description has its bytes"() {
    withMovie(fixture("movies/profile.mj2"), (movie) => {
      const [description] = movie.track(1).media.descriptions;
      const header = Buffer.from(description.jp2Header);
      assert.ok(header.includes(fixture("movies/profile.icc")));
      assert.ok(description.prefix instanceof Uint8Array && description.prefix.length === 0);
      header.fill(0);
      assert.notDeepEqual(movie.track(1).media.descriptions[0].jp2Header, header);
    });
  },

  "samples are those of the file"() {
    for (const { file, tracks } of movies) {
      const bytes = fixture(file);
      withMovie(bytes, (movie) => {
        for (const { id, samples } of tracks) {
          for (const { index, answer } of samples) {
            const given = outcome(
              () => movie.sample(id, index),
              (sample) => {
                const data = bytes.subarray(sample.offset, sample.offset + sample.length);
                same(movie.sampleData(id, index), data);
                return sample;
              },
            );
            assert.deepEqual(given, answer, `${file} ${id} ${index}`);
          }
        }
      });
    }
  },

  "the bytes of many samples are those of each"() {
    for (const { file, tracks } of movies) {
      withMovie(fixture(file), (movie) => {
        for (const { id } of tracks) {
          const { sampleCount } = movie.track(id);
          if (sampleCount === null) {
            assertThrows(() => movie.sampleData(id, 0), "UnsupportedError", "input_format");
            continue;
          }
          const each = [];
          for (let index = 0; index < sampleCount; index += 1) {
            each.push(movie.sampleData(id, index, null));
          }
          same(movie.sampleData(id, 0, sampleCount), Buffer.concat(each));
          same(movie.sampleData(id, 1, sampleCount - 1), Buffer.concat(each.slice(1)));
          same(movie.sampleData(id, sampleCount, 0), new Uint8Array(0));
          for (const [first, count] of [
            [sampleCount, undefined],
            [1, sampleCount],
            [1, 2 ** 32 - 1],
            [2 ** 32 - 1, 2n ** 32n - 1n],
          ]) {
            assert.equal(
              invalid(() => movie.sampleData(id, first, count)).message,
              `${count ?? 1} samples from ${first} are not in a track of ${sampleCount}`,
            );
          }
        }
      });
    }
  },

  "samples that share their bytes do not make more of them than the file has"() {
    const writer = new codec.Mj2Writer({ timescale: 1 });
    const video = writer.addVideoTrack({ timescale: 1, color: "grayscale" });
    const image = { width: 1, height: 1, components: [Uint8Array.of(7)] };
    const start = writer.encodeFrame(video, image, 1);
    const track = writer.addAudioTrack({
      encoding: "offset_binary",
      channels: 1,
      bitsPerSample: 8,
      sampleRate: 8000,
    });
    const sound = Uint8Array.from({ length: 4000 }, (_, index) => index % 251);
    const parts = Array.from({ length: 40 }, () => writer.writeAudio(track, sound));
    const end = Buffer.from(writer.finish());
    writer.free();
    // Every chunk becomes the first, and the bytes of the others go.
    const apart = parts[1].length;
    const first = start.length + parts[0].length - sound.length;
    const table = Buffer.alloc(4 * parts.length);
    parts.forEach((_, index) => table.writeUInt32BE(first + index * apart, 4 * index));
    const at = end.indexOf(table);
    assert.ok(at > 0);
    parts.forEach((_, index) => end.writeUInt32BE(first, at + 4 * index));
    const file = Buffer.concat([start, parts[0], end]);
    withMovie(file, (movie) => {
      const both = [...sound.subarray(2), ...sound.subarray(0, 2)];
      same(movie.sampleData(track, 2, sound.length), both);
      assertThrows(
        () => movie.sampleData(track, 0, parts.length * sound.length),
        "ResourceLimitError",
      );
    });
  },

  "a time gives what the facade shows there"() {
    let shown = 0;
    for (const { file, tracks } of movies) {
      withMovie(fixture(file), (movie) => {
        for (const { id, times } of tracks) {
          for (const { time, timescale, answer } of times) {
            const given = outcome(
              () => movie.sampleAt(id, BigInt(time), timescale),
              ({ edit, mediaTime, sample }) => {
                assert.deepEqual(sample, movie.sample(id, sample.index));
                shown += 1;
                return { edit, mediaTime, sample: sample.index };
              },
            );
            assert.deepEqual(given, answer, `${file} ${id} ${time}/${timescale}`);
          }
        }
      });
    }
    assert.ok(shown > 50, `${shown}`);
  },

  "only the start of the last frame without a duration is certain"() {
    withMovie(fixture("no_end.mj2"), (movie) => {
      const shown = movie.sampleAt(1, 4004, 60000);
      assert.equal(shown.mediaTime, 2002);
      assert.equal(shown.sample.index, 2);
      for (const time of [4005, 4006]) {
        assertThrows(() => movie.sampleAt(1, time, 60000), "UnsupportedError", "input_format");
      }
    });
  },

  "frames and their fields are decoded as the facade decodes them"() {
    let right = 0;
    for (const { file, tracks } of movies) {
      withMovie(fixture(file), (movie) => {
        for (const { id, frames } of tracks) {
          for (const { index, cases, refusal } of frames) {
            if (refusal) {
              assert.deepEqual(outcome(() => movie.decode(id, index)), refusal, file);
              continue;
            }
            for (const { picture, options, answer } of cases) {
              const all = { ...options, picture, maxOutputSamples };
              const given = outcome(() => movie.decode(id, index, all), decoded);
              assert.deepEqual(given, answer, `${file} ${index} ${JSON.stringify(all)}`);
              right += answer.error ? 0 : 1;
            }
          }
        }
      });
    }
    assert.ok(right > 90, `${right}`);
  },

  "a frame is rendered for a canvas"() {
    withMovie(fixture("movies/palette.mj2"), (movie) => {
      const { planes } = movie.decode(1, 1, { mode: "rendered" });
      const { data, width, height } = movie.decodeRgba(1, 1);
      assert.ok(data instanceof Uint8ClampedArray);
      assert.deepEqual([width, height, planes.length], [24, 18, 4]);
      const expected = planes[0].reduce(
        (all, _, at) => all.concat(planes.map((plane) => plane[at])),
        [],
      );
      assert.deepEqual([...data], expected);
      const part = { region: { x: 5, y: 4, width: 7, height: 3 } };
      assert.deepEqual([movie.decodeRgba(1, 1, part).width], [7]);
    });
    withMovie(fixture("movies/fields.mj2"), (movie) => {
      const field = movie.decodeRgba(1, 0, { picture: "top_field" });
      assert.deepEqual([field.width, field.height], [24, 9]);
    });
    withMovie(fixture("movies/any-profile.mj2"), (movie) => {
      assertThrows(() => movie.decodeRgba(1, 0), "UnsupportedError", "color_model");
      assert.equal(movie.decodeRgba(1, 0, { anyIccProfile: "perceptual" }).width, 24);
    });
  },

  "damaged copies are read or refused as the facade does"() {
    const whole = fixture(damaged.file);
    for (const { length, offset, value, answer } of damaged.cases) {
      const bytes = whole.slice(0, length);
      if (offset !== undefined) {
        bytes[offset] = value;
      }
      const given = outcome(
        () => withMovie(bytes, (movie) => movie.decode(1, 0, { maxOutputSamples })),
        decoded,
      );
      if (answer.message === "invalid parameter `movie`: no track") {
        assert.deepEqual([given.error, given.message], [answer.error, NO_TRACK]);
      } else if (/at least \d{11,} more bytes/.test(answer.message)) {
        // A size that the module has no number for is refused as that.
        assert.equal(given.error, answer.error);
        assert.match(given.message, /size overflowed parser limits$/);
      } else {
        assert.deepEqual(given, answer, `${length} ${offset} ${value}`);
      }
    }
  },

  "files that are not read are refused as the facade does"() {
    const refusals = files.filter(({ refusal }) => refusal);
    assert.equal(refusals.length, 7);
    for (const { file, refusal } of refusals) {
      assert.deepEqual(outcome(() => new codec.Mj2Movie(fixture(file))), refusal, file);
    }
  },

  "what a movie does not have is refused"() {
    withMovie(fixture("movies/film.mj2"), (movie) => {
      for (const call of [
        () => movie.track(4),
        () => movie.track(0),
        () => movie.sample(4, 0),
        () => movie.sampleData(4, 0),
        () => movie.sampleAt(4, 0, 1),
        () => movie.decode(4, 0),
        () => movie.decodeRgba(4, 0),
      ]) {
        assert.equal(invalid(call).message, NO_TRACK);
      }
      for (const call of [() => movie.decode(1, 3), () => movie.decodeRgba(1, 2n ** 32n - 1n)]) {
        assert.equal(invalid(call).message, "the track has no frame of this number");
      }
      assert.match(thrown(() => movie.decode(2, 0)).message, /./);
      assertThrows(() => movie.decode(1, 0, { maxOutputSamples: 100 }), "ResourceLimitError");
      assert.equal(
        invalid(() => movie.sample(1, 2n ** 32n - 1n)).message,
        "the track has no sample of this number",
      );
    });
    assertThrows(() => new codec.Mj2Movie(fixture("container-rgb.jp2")), "InvalidInputError");
    assertThrows(() => new codec.Decoder(fixture("movies/film.mj2")), "UnsupportedError", "input_format");
  },

  "an argument of another kind is refused"() {
    withMovie(fixture("movies/film.mj2"), (movie) => {
      const wrong = [undefined, null, -1, 1.5, NaN, "1", 2 ** 32, 2n ** 32n, {}, [1]];
      for (const value of wrong) {
        for (const call of [
          () => movie.track(value),
          () => movie.sample(value, 0),
          () => movie.sample(1, value),
          () => movie.sampleData(value, 0),
          () => movie.sampleData(1, value),
          () => movie.sampleData(1, 0, value ?? -1),
          () => movie.sampleAt(value, 0, 600),
          () => movie.sampleAt(1, 0, value),
          () => movie.decode(value, 0),
          () => movie.decode(1, value),
          () => movie.decodeRgba(1, value),
        ]) {
          invalid(call);
        }
      }
      for (const time of [undefined, null, -1, 0.5, 2 ** 53, 2n ** 64n, "0"]) {
        invalid(() => movie.sampleAt(1, time, 600));
      }
      for (const options of [
        { picture: "field" },
        { picture: 0 },
        { field: "top_field" },
        { mode: "rgba" },
        5,
      ]) {
        invalid(() => movie.decode(1, 0, options));
      }
      invalid(() => movie.decodeRgba(1, 0, { mode: "rendered" }));
      assert.equal(movie.decode(1, 0, { picture: null }).planes.length, 3);
    });
    for (const data of [undefined, null, {}, "mj2"]) {
      invalid(() => new codec.Mj2Movie(data));
    }
  },

  "the movie is a copy, and what it gives is the caller's"() {
    const bytes = fixture("movies/film.mj2");
    const movie = new codec.Mj2Movie(bytes);
    const first = movie.sampleData(1, 0);
    const kept = first.slice();
    bytes.fill(0);
    assert.deepEqual(movie.sampleData(1, 0), kept);
    const info = movie.info;
    movie.free();
    assert.deepEqual(first, kept);
    assert.equal(info.tracks.length, 3);
    assert.ok(thrown(() => movie.info));
  },

  "a script may change the options, and its own movie, while they are read"() {
    const movie = new codec.Mj2Movie(fixture("movies/film.mj2"));
    // A getter that uses the same object meets no lock and no other state.
    const options = {
      get reduce() {
        assert.equal(movie.info.tracks.length, 3);
        return 1;
      },
    };
    assert.equal(movie.decode(1, 0, options).width, 12);
    movie.free();
  },
});
