#!/bin/sh
# Exercise the actual Python binding with its Rust code under AddressSanitizer.
set -eu
toolchain=${EMUELLA_SANITISER_TOOLCHAIN:-nightly}
host=$(rustc "+$toolchain" -vV | sed -n 's/^host: //p')
if [ "$host" != x86_64-unknown-linux-gnu ]; then
  echo "The Python AddressSanitizer harness requires Linux GNU x86-64." >&2
  exit 1
fi
runtime=$(clang -print-file-name=libclang_rt.asan-x86_64.so)
test -f "$runtime" || { echo "Missing Clang AddressSanitizer runtime." >&2; exit 1; }
repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
output=$(mktemp -d "${TMPDIR:-/tmp}/emuella-python-asan.XXXXXX")
trap 'rm -rf -- "$output"' EXIT HUP INT TERM
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$output/target"}
export PYO3_PYTHON=${PYTHON:-python3}
cargo run --manifest-path "$repository_root/Cargo.toml" --locked \
  -p emuella-j2k-test-support --example python_binding_fixtures -- "$output/fixtures"
RUSTFLAGS="-Zsanitizer=address -Cdebug-assertions -Coverflow-checks" \
  cargo "+$toolchain" build --manifest-path "$repository_root/Cargo.toml" --locked \
  --target "$host" -p emuella-j2k-python
module="$output/emuella_j2k.abi3.so"
cp "$CARGO_TARGET_DIR/$host/debug/libemuella_j2k.so" "$module"
nm -D "$module" > "$output/symbols"
grep -q ' U __asan_init$' "$output/symbols"
grep -q ' U __asan_report_load' "$output/symbols"
# CPython and NumPy keep allocations until the process exits. The extension
# uses the runtime loaded before the interpreter starts.
env LD_PRELOAD="$runtime" ASAN_OPTIONS=detect_leaks=0 \
  EMUELLA_PYTHON_FIXTURES="$output/fixtures" \
  "$PYO3_PYTHON" -I -B "$repository_root/scripts/fuzz-python-decode.py" "$module"
