// The package gives the native facade's answers: every description, sample and
// refusal, and canvas pixels worked out here from the native samples.

import assert from "node:assert/strict";

import { answers, assertThrows, fixture, hash, load, run, withDecoder } from "./support.mjs";

const codec = await load();
const manifest = answers("manifest.json").fixtures;
const breadth = answers("wasm.json");

const camel = (name) => name.replace(/_([a-z])/g, (_, letter) => letter.toUpperCase());

/** A record of the manifest with the names that JavaScript uses. */
function renamed(value) {
  if (Array.isArray(value)) {
    return value.map(renamed);
  }
  if (value === null || typeof value !== "object") {
    return value;
  }
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) =>
      key === "dtype" ? ["arrayType", arrayType(item)] : [camel(key), renamed(item)],
    ),
  );
}

const arrayType = (dtype) =>
  ({
    uint8: "Uint8Array",
    int8: "Int8Array",
    uint16: "Uint16Array",
    int16: "Int16Array",
    uint32: "Uint32Array",
    int32: "Int32Array",
  })[dtype];

/** The manifest's request as this package's options. */
function options(request) {
  const { max_threads: _, region, tile, ...rest } = request;
  const named = renamed(rest);
  if (region) {
    const [x, y, width, height] = region;
    named.region = { x, y, width, height };
  }
  if (tile) {
    named.tile = { tileX: tile[0], tileY: tile[1] };
  }
  return named;
}

/** The numbers of a manifest `.planes` file, for each component. */
function nativePlanes(answer) {
  const bytes = fixture(answer.planes);
  let offset = 0;
  return answer.components.map(({ width, height, precision, signed }, index) => {
    const size = Math.ceil(precision / 8);
    const big = answer.byte_orders[index] === "big";
    return Array.from({ length: width * height }, () => {
      let value = 0;
      for (let place = 0; place < size; place += 1) {
        value += bytes[offset + (big ? size - 1 - place : place)] * 2 ** (8 * place);
      }
      offset += size;
      return signed && value >= 2 ** (8 * size - 1) ? value - 2 ** (8 * size) : value;
    });
  });
}

function check(call, expected, compare) {
  if (expected.error) {
    const { exception, feature } = expected.error;
    assertThrows(call, exception, feature ?? undefined);
  } else {
    compare(call());
  }
}

/** The nearest integer to `numerator / denominator`, halves upwards. */
const nearest = (numerator, denominator) =>
  Number((2n * numerator + denominator) / (2n * denominator));

/** Canvas pixels from the native samples, in exact arithmetic. */
function canvasPixels(answer) {
  const planes = nativePlanes(answer);
  const maxima = answer.components.map(({ precision }) => 2n ** BigInt(precision) - 1n);
  const pixels = [];
  for (let index = 0; index < answer.width * answer.height; index += 1) {
    const samples = planes.map((plane) => BigInt(plane[index]));
    const alpha = samples.length === 4 ? samples[3] : 1n;
    const alphaMaximum = samples.length === 4 ? maxima[3] : 1n;
    for (const channel of samples.length === 1 ? [0, 0, 0] : [0, 1, 2]) {
      const [value, maximum] = [samples[channel], maxima[channel]];
      if (answer.color_model !== "rgba_premultiplied") {
        pixels.push(nearest(value * 255n, maximum));
      } else if (alpha === 0n) {
        pixels.push(0);
      } else {
        const straight = nearest(value * alphaMaximum * 255n, maximum * alpha);
        pixels.push(Math.min(straight, 255));
      }
    }
    pixels.push(nearest(alpha * 255n, alphaMaximum));
  }
  return pixels;
}

await run({
  "inspection is the facade's"() {
    for (const { file, info } of manifest) {
      withDecoder(codec, fixture(file), (decoder) => {
        assert.deepEqual(decoder.info, renamed(info), file);
      });
    }
  },

  "a rendered shape is the facade's"() {
    for (const { file, rendered_shape: shape } of manifest) {
      withDecoder(codec, fixture(file), (decoder) => {
        check(
          () => decoder.renderedShape(),
          shape,
          (result) => assert.deepEqual(result, renamed(shape), file),
        );
      });
    }
  },

  "descriptions are the facade's"() {
    for (const { file, cases } of manifest) {
      withDecoder(codec, fixture(file), (decoder) => {
        for (const { request, describe } of cases) {
          check(
            () => decoder.describe(options(request)),
            describe,
            (result) => assert.deepEqual(result, renamed(describe), file),
          );
        }
      });
    }
  },

  "decoded samples are the facade's, in arrays of their own width and sign"() {
    const kinds = new Set();
    for (const { file, cases } of manifest) {
      withDecoder(codec, fixture(file), (decoder) => {
        for (const { request, decode } of cases) {
          check(
            () => decoder.decode(options(request)),
            decode,
            ({ planes, ...described }) => {
              const { byte_orders: _, planes: __, ...expected } = decode;
              assert.deepEqual(described, renamed(expected), file);
              const native = nativePlanes(decode);
              assert.equal(planes.length, native.length);
              planes.forEach((plane, index) => {
                const kind = described.components[index].arrayType;
                kinds.add(kind);
                assert.equal(plane.constructor.name, kind);
                assert.equal(plane.byteLength, plane.buffer.byteLength);
                assert.notEqual(plane.buffer, codec.memory.buffer);
                assert.deepEqual(Array.from(plane), native[index], `${file} ${index}`);
              });
            },
          );
        }
      });
    }
    // The encoder's cases below hold the unsigned kind of 32 bits.
    assert.deepEqual(
      [...kinds].sort(),
      ["Int16Array", "Int32Array", "Int8Array", "Uint16Array", "Uint8Array"],
    );
  },

  "every kind of stream that the encoder makes decodes as it does natively"() {
    const kinds = new Set();
    let decoded = 0;
    for (const { file, cases } of breadth.streams) {
      withDecoder(codec, fixture(file), (decoder) => {
        for (const { options: request, answer } of cases) {
          const named = { ...request, maxOutputSamples: breadth.maxOutputSamples };
          decoded += compare(() => decoder.decode(named), answer, `${file} ${JSON.stringify(request)}`, kinds);
        }
      });
    }
    assert.equal(kinds.size, 6);
    assert.ok(decoded > 400, `${decoded} requests decoded`);
  },

  "damaged streams end as they do natively"() {
    const names = new Set();
    let decoded = 0;
    for (const { file, cases } of breadth.damaged) {
      const whole = fixture(file);
      for (const { length, offset, value, answer } of cases) {
        const bytes = whole.slice(0, length ?? whole.length);
        if (offset !== undefined) {
          bytes[offset] = value;
        }
        const label = `${file} ${length ?? `${offset}=${value}`}`;
        const { maxOutputSamples } = breadth;
        decoded += compare(
          () => withDecoder(codec, bytes, (decoder) => decoder.decode({ maxOutputSamples })),
          answer,
          label,
          new Set(),
        );
        names.add(answer.error);
      }
    }
    assert.ok(decoded > 0);
    assert.ok(names.has("InvalidInputError") && names.has("UnsupportedError"));
  },

  "canvas pixels are the rendered samples scaled to 8 bits"() {
    const models = new Set();
    for (const { file, cases } of manifest) {
      withDecoder(codec, fixture(file), (decoder) => {
        for (const { request, decode } of cases) {
          if (request.mode !== "rendered") {
            continue;
          }
          const { mode: _, ...rest } = options(request);
          if (!decode.error && decode.components.some(({ signed }) => signed)) {
            assertThrows(() => decoder.decodeRgba(rest), "UnsupportedError", "color_model");
            continue;
          }
          check(
            () => decoder.decodeRgba(rest),
            decode,
            ({ width, height, data }) => {
              models.add(decode.color_model);
              assert.deepEqual([width, height], [decode.width, decode.height]);
              assert.ok(data instanceof Uint8ClampedArray);
              assert.equal(data.byteLength, data.buffer.byteLength);
              assert.deepEqual(Array.from(data), canvasPixels(decode), file);
            },
          );
        }
      });
    }
    assert.deepEqual([...models].sort(), ["grayscale", "rgb", "rgba", "rgba_premultiplied"]);
  },
});

/** Compare a decode with a native answer, and say whether it decoded. */
function compare(call, answer, label, kinds) {
  if (answer.error) {
    const error = assertThrows(call, answer.error, answer.feature ?? undefined);
    assert.equal(error.message, answer.message, label);
    return 0;
  }
  const { planes, components, ...image } = call();
  const { hash: expected, components: formats, ...rest } = answer;
  assert.deepEqual(image, rest, label);
  assert.deepEqual(
    components.map(({ precision, signed, width, height }) => [precision, signed, width, height]),
    formats,
    label,
  );
  components.forEach(({ arrayType: kind, width, height }, index) => {
    kinds.add(kind);
    assert.equal(planes[index].constructor.name, kind);
    assert.equal(planes[index].length, width * height);
  });
  assert.equal(hash(planes), expected, label);
  return 1;
}
