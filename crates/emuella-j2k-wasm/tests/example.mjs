// The example's worker and server in Node, which has no page to run. The
// worker gets a stand-in for a browser's messages and for its `fetch`.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

import { moduleDirectory, run } from "./support.mjs";

const example = join(import.meta.dirname, "..", "example");

const [width, height] = [20, 10];
const pixels = Uint8ClampedArray.from({ length: width * height * 4 }, (_, index) =>
  index % 4 === 3 ? 255 : (index * 7) % 256,
);

await run({
  async "the worker encodes, decodes and reports a refusal"() {
    const directory = mkdtempSync(join(tmpdir(), "emuella-j2k-wasm-example."));
    try {
      cpSync(moduleDirectory, join(directory, "package"), { recursive: true });
      cpSync(example, join(directory, "example"), { recursive: true });
      const answers = [];
      globalThis.self = {
        postMessage: (message, { transfer = [] } = {}) =>
          answers.push(structuredClone(message, { transfer })),
      };
      globalThis.fetch = async (url) =>
        new Response(readFileSync(fileURLToPath(url)), {
          headers: { "content-type": "application/wasm" },
        });
      await import(pathToFileURL(join(directory, "example", "worker.mjs")).href);
      const ask = async (request) => {
        await self.onmessage({ data: { id: answers.length, ...request } });
        const { id, ...answer } = answers.at(-1);
        assert.equal(id, answers.length - 1);
        return answer;
      };
      const file = {
        color: "srgb",
        channels: [
          { channel: 0, kind: "color", association: 1 },
          { channel: 1, kind: "color", association: 2 },
          { channel: 2, kind: "color", association: 3 },
          { channel: 3, kind: "opacity", association: "image" },
        ],
      };
      const { result } = await ask({
        task: "encode",
        image: { width, height, data: pixels },
        file,
        options: { componentTransform: true },
      });
      const decoded = await ask({ task: "decode", data: result.buffer });
      assert.deepEqual(decoded, { result: { width, height, data: pixels } });
      const { error } = await ask({ task: "decode", data: new ArrayBuffer(9) });
      assert.equal(error.name, "InvalidInputError");
      assert.equal(error.stopped, false);
    } finally {
      rmSync(directory, { recursive: true });
      delete globalThis.self;
    }
  },

  async "the server gives the page, its scripts and the module, and nothing else"() {
    const { request } = await import("node:http");
    const server = spawn(process.execPath, [join(example, "serve.mjs"), moduleDirectory, "0"], {
      stdio: ["ignore", "pipe", "inherit"],
    });
    try {
      const [address] = await once(createInterface(server.stdout), "line");
      const get = async (path) => {
        const sent = request({ port: new URL(address).port, host: "127.0.0.1", path }).end();
        const [response] = await once(sent, "response");
        const chunks = await response.toArray();
        const type = response.headers["content-type"];
        return { status: response.statusCode, type, body: Buffer.concat(chunks) };
      };
      const page = await get("/");
      assert.equal(page.type, "text/html");
      const script = String(page.body).match(/src="([^"]+)"/)[1];
      for (const [path, type, file] of [
        [`/${script}`, "text/javascript", join(example, "page.mjs")],
        ["/example/worker.mjs", "text/javascript", join(example, "worker.mjs")],
        [
          "/package/emuella_j2k_wasm.js",
          "text/javascript",
          join(moduleDirectory, "emuella_j2k_wasm.js"),
        ],
        [
          "/package/emuella_j2k_wasm_bg.wasm",
          "application/wasm",
          join(moduleDirectory, "emuella_j2k_wasm_bg.wasm"),
        ],
      ]) {
        const { status, type: actual, body } = await get(path);
        assert.deepEqual([status, actual], [200, type], path);
        assert.ok(body.equals(readFileSync(file)), path);
      }
      for (const path of ["/package/package.json", "/example/../example/serve.mjs", "/package/%2e%2e%2fpackage.json"]) {
        assert.equal((await get(path)).status, 404, path);
      }
    } finally {
      server.kill();
      await once(server, "exit");
    }
  },
});
