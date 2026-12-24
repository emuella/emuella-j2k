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
  const [, body] = declarations.match(new RegExp(`^export interface ${name} .*?{\n(.*?)^}`, "ms"));
  const names = [...body.matchAll(/^ {4}(\w+)\??:/gm)].map(([, property]) => property);
  assert.ok(names.length > 0, name);
  return names;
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

/** Report each test, and fail the process at the end if one failed. */
export async function run(tests) {
  let failures = 0;
  for (const [name, test] of Object.entries(tests)) {
    try {
      await test();
      console.log(`ok   ${name}`);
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
