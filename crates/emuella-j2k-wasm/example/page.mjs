// @ts-check
/// <reference lib="dom" />
// A page that encodes a picture as a JP2 or JPH file, and shows such files. It
// needs no server beyond one for these files, and sends nothing anywhere.

/** @type {Worker | undefined} */
let worker;
/** @type {Map<number, { resolve: (result: any) => void, reject: (error: Error) => void }>} */
const waiting = new Map();
let requests = 0;

/** Drop the worker and everything asked of it. The next request starts another. */
function stop(/** @type {string} */ reason) {
  worker?.terminate();
  worker = undefined;
  for (const { reject } of waiting.values()) {
    reject(new Error(reason));
  }
  waiting.clear();
}

function start() {
  const started = new Worker(new URL("worker.mjs", import.meta.url), { type: "module" });
  started.onmessage = ({ data: { id, result, error } }) => {
    const request = waiting.get(id);
    waiting.delete(id);
    if (error) {
      request?.reject(Object.assign(new Error(error.message), { name: error.name }));
      if (error.stopped) {
        stop("the codec stopped");
      }
    } else {
      request?.resolve(result);
    }
  };
  started.onerror = () => {
    // A late error of a worker that was replaced is not about its successor.
    if (worker === started) {
      stop("the worker did not start");
    }
  };
  return started;
}

/**
 * @param {object} request
 * @param {Transferable[]} transfer
 * @returns {Promise<any>}
 */
function ask(request, transfer) {
  worker ??= start();
  requests += 1;
  const id = requests;
  worker.postMessage({ id, ...request }, transfer);
  return new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
}

/**
 * @template {keyof HTMLElementTagNameMap} Tag
 * @param {Tag} tag
 * @param {Record<string, unknown>} properties
 * @param {(Node | string)[]} children
 * @returns {HTMLElementTagNameMap[Tag]}
 */
function element(tag, properties = {}, ...children) {
  const made = Object.assign(document.createElement(tag), properties);
  made.append(...children);
  return made;
}

const format = element("select", { id: "format" }, ...["jp2", "jph"].map((name) => new Option(name)));
const quality = element(
  "select",
  { id: "quality" },
  new Option("lossless", ""),
  new Option("50 dB", "50000"),
  new Option("40 dB", "40000"),
);
const picture = element("input", { id: "picture", type: "file", accept: "image/*" });
const coded = element("input", { id: "coded", type: "file", accept: ".jp2,.jph,.j2k,.j2c,.jhc" });
const status = element("output", { id: "status" });
const link = element("a", { id: "link", hidden: true }, "Save the file");
const canvas = element("canvas", { id: "canvas" });
canvas.style.maxWidth = "100%";
const cancel = element("button", { id: "cancel", type: "button" }, "Cancel");

document.body.append(
  element("h1", {}, "emuella-j2k in a browser"),
  element("p", {}, element("label", {}, "Format ", format), " ",
    element("label", {}, "Quality ", quality)),
  element("p", {}, element("label", {}, "Encode a picture ", picture)),
  element("p", {}, element("label", {}, "Show a JPEG 2000 file ", coded), " ", cancel),
  element("p", {}, status, " ", link),
  canvas,
);

/** The pixels of a picture that the browser can read. */
async function pixels(/** @type {Blob} */ blob) {
  const bitmap = await createImageBitmap(blob);
  const { width, height } = bitmap;
  const context = new OffscreenCanvas(width, height).getContext("2d");
  if (!context) {
    throw new Error("the browser has no canvas");
  }
  context.drawImage(bitmap, 0, 0);
  bitmap.close();
  return context.getImageData(0, 0, width, height);
}

async function encode(/** @type {File} */ file) {
  const { width, height, data } = await pixels(file);
  const start = performance.now();
  /** @type {Uint8Array<ArrayBuffer>} */
  const bytes = await ask(
    {
      task: "encode",
      image: { width, height, data },
      file: {
        format: format.value,
        color: "srgb",
        channels: [
          { channel: 0, kind: "color", association: 1 },
          { channel: 1, kind: "color", association: 2 },
          { channel: 2, kind: "color", association: 3 },
          { channel: 3, kind: "opacity", association: "image" },
        ],
      },
      options: {
        componentTransform: true,
        coding: { blockCoder: format.value === "jph" ? "high_throughput" : "classic" },
        layers: quality.value
          ? { kind: "psnr_millidecibels", values: [Number(quality.value)] }
          : null,
      },
    },
    [data.buffer],
  );
  const time = Math.round(performance.now() - start);
  URL.revokeObjectURL(link.href);
  link.href = URL.createObjectURL(new Blob([bytes], { type: `image/${format.value}` }));
  link.download = `${file.name.replace(/\.[^.]*$/, "")}.${format.value}`;
  link.hidden = false;
  const size = bytes.length;
  await show(bytes.buffer);
  return `${width} by ${height} pixels in ${size} bytes, encoded in ${time} ms`;
}

async function show(/** @type {ArrayBuffer} */ data) {
  const start = performance.now();
  const { width, height, data: rgba } = await ask({ task: "decode", data }, [data]);
  const time = Math.round(performance.now() - start);
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d")?.putImageData(new ImageData(rgba, width, height), 0, 0);
  return `${width} by ${height} pixels, decoded in ${time} ms`;
}

/** Do `work` with the file that an input gives, and say how it ended. */
function handle(
  /** @type {HTMLInputElement} */ input,
  /** @type {(file: File) => Promise<string>} */ work,
) {
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) {
      return;
    }
    status.value = "Working";
    try {
      status.value = await work(file);
    } catch (error) {
      const { name, message } = /** @type {Error} */ (error);
      status.value = `${name}: ${message}`;
    }
    input.value = "";
  };
}

handle(picture, encode);
handle(coded, async (file) => show(await file.arrayBuffer()));
cancel.onclick = () => stop("cancelled");
