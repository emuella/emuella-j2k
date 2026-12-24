#!/bin/sh
# Build the WebAssembly package, write the native facade's answers for the
# project-authored fixtures, and run the package's tests in Node. The tests
# are plain scripts: they need no npm package.
set -eu

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)

cleanup_target=false
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$(mktemp -d "${TMPDIR:-/tmp}/emuella-j2k-wasm.XXXXXX")
  cleanup_target=true
fi
export CARGO_TARGET_DIR
output=$(mktemp -d "${TMPDIR:-/tmp}/emuella-j2k-wasm-tests.XXXXXX")
if [ "$cleanup_target" = true ]; then
  trap 'rm -rf -- "$CARGO_TARGET_DIR" "$output"' EXIT HUP INT TERM
else
  trap 'rm -rf -- "$output"' EXIT HUP INT TERM
fi

sh "$repository_root/scripts/build-wasm.sh" "$output/faults" --features fault-injection
sh "$repository_root/scripts/build-wasm.sh" "$output/package"

for example in python_binding_fixtures wasm_answers; do
  cargo run --manifest-path "$repository_root/Cargo.toml" --locked \
    -p emuella-j2k-test-support --example "$example" -- "$output/fixtures"
done

for tests in decode jpx jpx_write mj2 mj2_write encode part2 interface memory declarations example; do
  echo "WebAssembly package tests: $tests"
  node "$repository_root/crates/emuella-j2k-wasm/tests/$tests.mjs" \
    "$output/package" "$output/faults" "$output/fixtures"
done
