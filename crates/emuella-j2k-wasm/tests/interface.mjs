// The JavaScript side of the interface: what counts as input and as options,
// what every refusal looks like, and who owns what a call returns.

import assert from "node:assert/strict";
import { runInNewContext } from "node:vm";

import { assertThrows, fixture, load, run, thrown, withDecoder } from "./support.mjs";

const codec = await load();
const bytes = fixture("container-rgb.jp2");
const raw = fixture("general-part1.j2k");
const whole = withDecoder(codec, bytes, (decoder) => decoder.decode());

const invalid = (call) => assertThrows(call, "InvalidArgumentError");

/** The offset of a codestream's SIZ marker segment. */
function sizOffset(codestream) {
  const view = new DataView(codestream.buffer, codestream.byteOffset, codestream.byteLength);
  for (let offset = 0; offset + 1 < codestream.length; offset += 1) {
    if (view.getUint16(offset) === 0xff51) {
      return offset;
    }
  }
  return assert.fail("no SIZ marker segment");
}

await run({
  "input is any view or buffer"() {
    const padded = new Uint8Array(bytes.length + 7);
    padded.set(bytes, 5);
    const shared = new SharedArrayBuffer(bytes.length);
    new Uint8Array(shared).set(bytes);
    const foreign = runInNewContext("bytes => Uint8Array.from(bytes)");
    for (const data of [
      bytes,
      padded.subarray(5, 5 + bytes.length),
      new DataView(padded.buffer, 5, bytes.length),
      bytes.slice().buffer,
      shared,
      new Uint8Array(shared),
      foreign(bytes),
      foreign(bytes).buffer,
    ]) {
      withDecoder(codec, data, (decoder) => assert.deepEqual(decoder.decode(), whole));
    }
  },

  "input of any other type is refused"() {
    const detached = new Uint8Array(64);
    structuredClone(detached.buffer, { transfer: [detached.buffer] });
    for (const data of [
      undefined,
      null,
      5,
      "jp2",
      {},
      Array.from(bytes),
      { byteLength: 4, buffer: bytes.buffer, byteOffset: 0 },
      detached,
      detached.buffer,
    ]) {
      invalid(() => new codec.Decoder(data));
    }
  },

  "input that a 32-bit module cannot hold is refused, not cut"() {
    // The second length would be that of the file as 32 bits. Not every engine
    // can make such an array, so this one only says that it is so long.
    class Vast extends Uint8Array {
      get byteLength() {
        return 2 ** 32 + super.byteLength;
      }
    }
    for (const data of [new Uint8Array(2 ** 31), Vast.from(bytes)]) {
      assertThrows(() => new codec.Decoder(data), "ResourceLimitError");
    }
  },

  "input that is no image is invalid"() {
    assertThrows(() => new codec.Decoder(new Uint8Array(0)), "InvalidInputError");
    assertThrows(() => new codec.Decoder(new Uint8Array(64)), "InvalidInputError");
  },

  "absent, undefined and null options mean the default"() {
    withDecoder(codec, bytes, (decoder) => {
      for (const options of [
        undefined,
        null,
        {},
        { mode: undefined, region: null, reduce: null, components: null, maxOutputSamples: null },
      ]) {
        assert.deepEqual(decoder.decode(options), whole);
      }
    });
  },

  "integers are safe integers or BigInts"() {
    withDecoder(codec, raw, (decoder) => {
      const numbers = decoder.decode({
        region: { x: 2, y: 3, width: 11, height: 9 },
        reduce: 1,
        components: [2, 0],
        maxQualityLayers: 1,
        maxOutputSamples: 5000,
      });
      const bigints = decoder.decode({
        region: { x: 2n, y: 3n, width: 11n, height: 9n },
        reduce: 1n,
        components: [2n, 0n],
        maxQualityLayers: 1n,
        maxOutputSamples: 5000n,
      });
      assert.deepEqual(bigints, numbers);
      assert.deepEqual(
        decoder.decode({ maxOutputSamples: 2n ** 64n - 1n }),
        decoder.decode({ maxOutputSamples: Number.MAX_SAFE_INTEGER }),
      );
    });
  },

  "a number that is not exactly in range is refused, not narrowed"() {
    withDecoder(codec, raw, (decoder) => {
      const wrong = [-1, 1.5, NaN, Infinity, 2 ** 53, "1", true, {}, [1], -1n, 2n ** 64n];
      const region = { x: 0, y: 0, width: 8, height: 8 };
      const tile = { tileX: 0, tileY: 0 };
      const cases = [];
      for (const value of [...wrong, 2 ** 32, 2 ** 32 + 1, 2n ** 32n + 1n]) {
        for (const name of Object.keys(region)) {
          cases.push({ region: { ...region, [name]: value } });
        }
        for (const name of Object.keys(tile)) {
          cases.push({ tile: { ...tile, [name]: value } });
        }
      }
      for (const value of [...wrong, 256, 257n]) {
        cases.push({ reduce: value });
      }
      for (const value of [...wrong, 2 ** 16, 2 ** 16 + 1]) {
        cases.push({ maxQualityLayers: value }, { components: [value] });
      }
      for (const value of [...wrong]) {
        cases.push({ maxOutputSamples: value });
      }
      for (const options of cases) {
        const error = invalid(() => decoder.decode(options));
        assert.match(error.message, /must be an integer from 0 to 2\^/);
        invalid(() => decoder.describe(options));
        invalid(() => decoder.decodeRgba(options));
      }
    });
  },

  "options of the wrong shape are refused"() {
    withDecoder(codec, bytes, (decoder) => {
      for (const options of [
        5,
        "rendered",
        true,
        [],
        { reduced: 1 },
        { max_quality_layers: 1 },
        { maxThreads: 1 },
        { mode: "render" },
        { mode: 1 },
        { componentDomain: "IMAGE" },
        { region: [0, 0, 4, 4] },
        { region: 4 },
        { region: { x: 0, y: 0, width: 4 } },
        { region: { x: 0, y: 0, width: 4, height: 4, depth: 1 } },
        { tile: { x: 0, y: 0 } },
        { components: 0 },
        { components: { length: 1, 0: 0 } },
        { components: new Proxy([0], { get: () => 2 ** 32 }) },
        { components: [, 0] },
        { components: new Array(16385).fill(0) },
        { anyIccProfile: "relative" },
        { iccBlackPointCompensation: 1 },
      ]) {
        invalid(() => decoder.decode(options));
        invalid(() => decoder.describe(options));
      }
      invalid(() => decoder.decodeRgba({ mode: "rendered" }));
      invalid(() => decoder.renderedShape({ region: null }));
      const long = invalid(() => decoder.decode({ ["n".repeat(1 << 20)]: 1 }));
      assert.ok(long.message.length < 200);
    });
  },

  "the codec's own refusals keep their kinds"() {
    withDecoder(codec, raw, (decoder) => {
      for (const options of [
        { region: { x: 0, y: 0, width: 0, height: 1 } },
        { tile: { tileX: 9, tileY: 0 } },
        { components: [] },
        { components: [4] },
        { maxQualityLayers: 0 },
        { mode: "rendered", componentDomain: "codestream" },
      ]) {
        invalid(() => decoder.decode(options));
      }
      for (const options of [
        { reduce: 33 },
        { region: { x: 0, y: 0, width: 1, height: 1 }, tile: { tileX: 0, tileY: 0 } },
      ]) {
        assertThrows(() => decoder.decode(options), "UnsupportedError", "partial_decode_mode");
      }
      for (const options of [
        { maxOutputSamples: 1 },
        { region: { x: 2 ** 32 - 1, y: 0, width: 2 ** 32 - 1, height: 1 } },
      ]) {
        assertThrows(() => decoder.decode(options), "ResourceLimitError");
      }
      assertThrows(() => decoder.decodeRgba(), "UnsupportedError", "color_model");
    });
    withDecoder(codec, bytes, (decoder) => {
      const refusal = ["UnsupportedError", "component_layout"];
      assertThrows(() => decoder.describe({ mode: "rendered" }), ...refusal);
    });
  },

  "a size beyond the default limit is refused before its samples are held"() {
    // Declare 16,384 by 16,384 samples for each component, in as many tiles as
    // before: the first component alone passes the default limit.
    const file = raw.slice();
    const [size, tile] = [16384, Math.ceil(16384 / 3)];
    const view = new DataView(file.buffer);
    const siz = sizOffset(file);
    for (const [field, value] of [
      [6, size], // Xsiz
      [10, size], // Ysiz
      [14, 0], // XOsiz
      [18, 0], // YOsiz
      [22, tile], // XTsiz
      [26, tile], // YTsiz
      [30, 0], // XTOsiz
      [34, 0], // YTOsiz
    ]) {
      view.setUint32(siz + field, value);
    }
    withDecoder(codec, file, (decoder) => {
      const before = codec.memory.buffer.byteLength;
      assertThrows(() => decoder.decode(), "ResourceLimitError");
      assertThrows(() => decoder.describe(), "ResourceLimitError");
      assert.equal(codec.memory.buffer.byteLength, before);
    });
  },

  "an exception of the caller's own passes through"() {
    const mine = new RangeError("mine");
    const raise = () => {
      throw mine;
    };
    const trap = (name, target) => new Proxy(target, { [name]: raise });
    const element = Object.defineProperty([0], 0, { get: raise });
    const { proxy: revoked, revoke } = Proxy.revocable({}, {});
    revoke();
    const cases = [
      [{ get reduce() { return raise(); } }, mine],
      [{ region: { get x() { return raise(); }, y: 0, width: 1, height: 1 } }, mine],
      [{ components: element }, mine],
      [{ components: trap("get", [0]) }, mine],
      [trap("ownKeys", {}), mine],
      [{ tile: trap("getOwnPropertyDescriptor", { tileX: 0 }) }, mine],
      [revoked, undefined],
      [{ region: revoked }, undefined],
      [{ components: revoked }, undefined],
    ];
    const large = new Uint8Array(4 << 20);
    large.set(raw);
    let warm;
    // More rounds than the module has places for borrowed arguments.
    for (let round = 0; round < 1200; round += 1) {
      // Many calls on one small decoder, or a few on ones that a leak would show.
      withDecoder(codec, round % 100 === 0 ? large : raw, (decoder) => {
        for (const [options, expected] of cases) {
          for (const method of ["decode", "describe", "decodeRgba"]) {
            const error = thrown(() => decoder[method](options));
            assert.ok(expected ? error === expected : error instanceof TypeError, String(error));
          }
        }
      });
      if (round === 100) {
        warm = codec.memory.buffer.byteLength;
      }
    }
    assert.equal(codec.memory.buffer.byteLength, warm);
    for (const view of [Uint8Array, DataView]) {
      class Raising extends view {
        get byteOffset() {
          return raise();
        }
      }
      assert.equal(thrown(() => new codec.Decoder(new Raising(bytes.slice().buffer))), mine);
    }
    withDecoder(codec, bytes, (decoder) => assert.deepEqual(decoder.decode(), whole));
  },

  "input may call the package while it is read"() {
    class Reentrant extends Uint8Array {
      get byteLength() {
        withDecoder(codec, raw, (decoder) => decoder.decode());
        return super.byteLength;
      }
    }
    withDecoder(codec, Reentrant.from(bytes), (decoder) => {
      assert.deepEqual(decoder.decode(), whole);
    });
  },

  "options may call the decoder while they are read"() {
    withDecoder(codec, bytes, (decoder) => {
      const options = {
        get reduce() {
          assert.deepEqual(decoder.decode(), whole);
          return 0;
        },
      };
      assert.deepEqual(decoder.decode(options), whole);
    });
  },

  "results are the caller's, and outlive the decoder"() {
    const input = bytes.slice();
    const decoder = new codec.Decoder(input);
    input.fill(0);
    const { info } = decoder;
    info.image.width = 0;
    assert.notEqual(decoder.info.image.width, 0);
    const first = decoder.decode();
    first.planes[0].fill(0);
    const second = decoder.decode();
    assert.deepEqual(second, whole);
    const canvas = decoder.decodeRgba();
    const copy = structuredClone(canvas);
    decoder.free();
    withDecoder(codec, raw, (other) => other.decode());
    assert.deepEqual(second, whole);
    assert.deepEqual(canvas, copy);
    // They can be given to another thread without a copy.
    structuredClone(second, { transfer: second.planes.map((plane) => plane.buffer) });
    assert.equal(second.planes[0].length, 0);
  },

  "a freed decoder throws"() {
    const decoder = new codec.Decoder(bytes);
    decoder[Symbol.dispose]();
    for (let call = 0; call < 1200; call += 1) {
      assert.equal(thrown(() => decoder.decode({})).name, "Error");
      assert.equal(thrown(() => decoder.info).name, "Error");
    }
    withDecoder(codec, bytes, (next) => assert.deepEqual(next.decode(), whole));
  },
});
