// Serve the example page on this machine:
//
//   node serve.mjs PACKAGE [PORT]
//
// PACKAGE is the directory that `scripts/build-wasm.sh` wrote. The page is
// nothing but a script, so any page with that script element does the same.

import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { join } from "node:path";

const [packageDirectory, port = "8000"] = process.argv.slice(2);
if (!packageDirectory) {
  console.error("usage: node serve.mjs PACKAGE [PORT]");
  process.exit(2);
}

const PAGE = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>emuella-j2k in a browser</title>
<script type="module" src="example/page.mjs"></script>
`;
const JAVASCRIPT = "text/javascript";
/** Everything that a browser may ask for. */
const files = new Map([
  ["/example/page.mjs", [join(import.meta.dirname, "page.mjs"), JAVASCRIPT]],
  ["/example/worker.mjs", [join(import.meta.dirname, "worker.mjs"), JAVASCRIPT]],
  [
    "/package/emuella_j2k_wasm.js",
    [join(packageDirectory, "emuella_j2k_wasm.js"), JAVASCRIPT],
  ],
  [
    "/package/emuella_j2k_wasm_bg.wasm",
    [join(packageDirectory, "emuella_j2k_wasm_bg.wasm"), "application/wasm"],
  ],
]);

const server = createServer(async ({ url }, response) => {
  const { pathname } = new URL(url ?? "/", "http://localhost");
  if (pathname === "/") {
    response.setHeader("content-type", "text/html").end(PAGE);
    return;
  }
  const file = files.get(pathname);
  if (!file) {
    response.writeHead(404).end();
    return;
  }
  const [path, type] = file;
  try {
    const bytes = await readFile(path);
    response.setHeader("content-type", type).end(bytes);
  } catch (error) {
    console.error(error);
    response.writeHead(500).end();
  }
});
server.listen(Number(port), "127.0.0.1", () => {
  const address = server.address();
  console.log(`http://localhost:${typeof address === "object" && address?.port}/`);
});
