// @ts-check
/// <reference lib="dom" />
// The worker of the example page: it encodes and decodes away from the page's
// own thread. It answers each message `{ id, task, ... }` with the same `id`.

// @ts-types="../package/emuella_j2k_wasm.d.ts"
import init, { Decoder, encodeFile } from "../package/emuella_j2k_wasm.js";

/**
 * @typedef {{ task: "encode", image: import("../package/emuella_j2k_wasm.js").EncodeImage,
 *   file: import("../package/emuella_j2k_wasm.js").FileOptions,
 *   options: import("../package/emuella_j2k_wasm.js").EncodeOptions }
 *   | { task: "decode", data: ArrayBuffer }} Request
 */

const ready = init();

/** @param {Request} request */
function perform(request) {
  if (request.task === "encode") {
    return encodeFile(request.image, request.file, request.options);
  }
  const decoder = new Decoder(request.data);
  try {
    return decoder.decodeRgba();
  } finally {
    decoder.free();
  }
}

/** @param {MessageEvent<Request & { id: number }>} event */
self.onmessage = async ({ data: request }) => {
  const { id } = request;
  try {
    await ready;
    const result = perform(request);
    const { buffer } = "data" in result ? result.data : result;
    self.postMessage({ id, result }, { transfer: [buffer] });
  } catch (error) {
    const { name, message } = /** @type {Error} */ (error);
    // After either of these the module does nothing more, and the page has to
    // start another worker.
    const stopped = name === "InternalError" || error instanceof WebAssembly.RuntimeError;
    self.postMessage({ id, error: { name, message, stopped } });
  }
};
