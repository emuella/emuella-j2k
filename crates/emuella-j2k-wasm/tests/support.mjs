// What the tests share: loading a new instance of the module, and comparing
// its answers with those that the native facade wrote.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

export const [moduleDirectory, faultDirectory, fixtureDirectory] = process.argv.slice(2);

export const fixture = (name) => new Uint8Array(readFileSync(join(fixtureDirectory, name)));
export const answers = (name) => JSON.parse(readFileSync(join(fixtureDirectory, name), "utf8"));

/** A name of the Python binding as JavaScript spells it. */
export const camel = (name) => name.replace(/_([a-z])/g, (_, letter) => letter.toUpperCase());

export const declarations = readFileSync(join(moduleDirectory, "emuella_j2k_wasm.d.ts"), "utf8");

/** The properties of an interface in the package's own declarations. */
export function optionNames(name) {
  const [, body] = declarations.match(new RegExp(`^export interface ${name.replace("<", "\\<")} .*?{\n(.*?)^}`, "ms"));
  const names = [...body.matchAll(/^ {4}(\w+)\??:/gm)].map(([, property]) => property);
  assert.ok(names.length > 0, name);
  return names;
}

/** A record of the manifest with the names that JavaScript uses. */
export function renamed(value) {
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

/** Bytes of a manifest, those of a file or hexadecimal digits, or another value. */
export function value(item) {
  if (item?.file) {
    return fixture(item.file);
  }
  return item?.bytes === undefined ? item : Uint8Array.from(Buffer.from(item.bytes, "hex"));
}

/** Arguments of the Python binding with the names that JavaScript uses. */
export const named = (record) =>
  Object.fromEntries(Object.entries(record).map(([name, item]) => [camel(name), item]));

/** The options of a file as this package takes them. */
export function fileOptions(given) {
  const formats = (list) => list.map(([precision, signed]) => ({ precision, signed }));
  const { color, palette, header, metadata, channels, ...rest } = given;
  const options = named(rest);
  for (const name of ["captureResolution", "displayResolution"]) {
    options[name] &&= named(options[name]);
  }
  return {
    ...options,
    color: Array.isArray(color) ? { kind: color[0], profile: value(color[1]) } : color,
    palette: palette && {
      columns: formats(palette.columns),
      entries: palette.entries,
      mapping: palette.mapping.map((source) =>
        Array.isArray(source)
          ? { component: source[0], column: source[1] }
          : { component: source },
      ),
    },
    channels: channels?.map(([channel, kind, association]) => ({ channel, kind, association })),
    metadata: metadata?.map(([kind, first, second]) => ({
      xml: () => ({ kind, document: value(first) }),
      uuid: () => ({ kind, id: value(first), data: value(second) }),
      uuid_info: () => ({ kind, ids: first.map(value), url: second }),
      intellectual_property: () => ({ kind, data: value(first) }),
    })[kind]()),
    header: header && {
      width: header[0],
      height: header[1],
      components: formats(header[2]),
    },
  };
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

/** The numbers of a manifest `.planes` file, for each component. */
export function nativePlanes(answer) {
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

let instances = 0;

/** Evaluate the package anew, which gives an instance with its own memory. */
async function instance(directory) {
  instances += 1;
  const url = pathToFileURL(join(directory, "emuella_j2k_wasm.js"));
  const module = await import(`${url}?instance=${instances}`);
  const bytes = readFileSync(join(directory, "emuella_j2k_wasm_bg.wasm"));
  const { memory } = module.initSync({ module: bytes });
  return { ...module, memory };
}

export const load = () => instance(moduleDirectory);
export const loadWithFaults = () => instance(faultDirectory);

/** Run `use` with a decoder of `bytes` and free it. */
export function withDecoder(codec, bytes, use) {
  const decoder = new codec.Decoder(bytes);
  try {
    return use(decoder);
  } finally {
    decoder.free();
  }
}

/** The typed error that `call` throws. */
export function thrown(call) {
  try {
    call();
  } catch (error) {
    assert.ok(error instanceof Error, String(error));
    return error;
  }
  return assert.fail("the call did not throw");
}

export function assertThrows(call, name, feature) {
  const error = thrown(call);
  assert.equal(error.name, name, error.message);
  assert.equal(error.feature, feature, error.message);
  assert.ok(error.message.length > 0);
  return error;
}

/** FNV-1a over each sample as 32 bits, over every plane in turn. */
export function hash(planes) {
  let value = 0x811c9dc5;
  for (const plane of planes) {
    for (const sample of plane) {
      value = Math.imul(value ^ sample, 0x01000193);
    }
  }
  return value >>> 0;
}

/** What a test returns when this machine lacks what it needs. */
export const SKIPPED = Symbol("skipped");

/** Report each test, and fail the process at the end if one failed. */
export async function run(tests) {
  let failures = 0;
  for (const [name, test] of Object.entries(tests)) {
    try {
      const skipped = (await test()) === SKIPPED;
      console.log(`${skipped ? "SKIP" : "ok  "} ${name}`);
    } catch (error) {
      failures += 1;
      console.error(`FAIL ${name}\n${error.stack}`);
    }
  }
  if (failures > 0) {
    console.error(`${failures} of ${Object.keys(tests).length} tests failed`);
    process.exitCode = 1;
  }
}
