#!/bin/sh
# Build the WebAssembly package into a directory:
#
#   sh scripts/build-wasm.sh OUTPUT [cargo build arguments]
#
# OUTPUT gets the module, its JavaScript and TypeScript declarations, a
# package.json and the licence files. It needs the wasm32-unknown-unknown
# target and the `wasm-bindgen` command of the version that Cargo.lock holds.
# Nothing here is published, and no output belongs in the repository.
set -eu

if [ "$#" -lt 1 ]; then
  echo "usage: sh scripts/build-wasm.sh OUTPUT [cargo build arguments]" >&2
  exit 2
fi
output=$1
shift

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
package=$repository_root/crates/emuella-j2k-wasm
target=wasm32-unknown-unknown

locked=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;}' \
  "$repository_root/Cargo.lock")
installed=$(wasm-bindgen --version | sed 's/^wasm-bindgen //')
if [ "$installed" != "$locked" ]; then
  echo "wasm-bindgen $locked is required, and $installed is installed" >&2
  exit 1
fi

cargo build --manifest-path "$repository_root/Cargo.toml" --locked --release \
  --target "$target" -p emuella-j2k-wasm "$@"
mkdir -p "$output"
wasm-bindgen --target web --out-dir "$output" \
  "${CARGO_TARGET_DIR:-$repository_root/target}/$target/release/emuella_j2k_wasm.wasm"

version=$(sed -n '/^\[workspace.package\]$/,/^\[/s/^version = "\(.*\)"$/\1/p' \
  "$repository_root/Cargo.toml")
cat > "$output/package.json" <<JSON
{
  "name": "emuella-j2k-wasm",
  "version": "$version",
  "private": true,
  "license": "Apache-2.0 AND BSD-2-Clause",
  "type": "module",
  "exports": {
    ".": {
      "types": "./emuella_j2k_wasm.d.ts",
      "default": "./emuella_j2k_wasm.js"
    },
    "./emuella_j2k_wasm_bg.wasm": "./emuella_j2k_wasm_bg.wasm"
  }
}
JSON
rm -rf -- "$output/THIRD_PARTY_LICENSES"
cp -R "$package/LICENSE-APACHE-2.0" "$package/LICENSE-OPENJPH-BSD-2-CLAUSE" \
  "$package/NOTICE" "$package/THIRD_PARTY.md" \
  "$package/THIRD_PARTY_DEPENDENCIES.md" "$package/THIRD_PARTY_LICENSES" "$output/"
