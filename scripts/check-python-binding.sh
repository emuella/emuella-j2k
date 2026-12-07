#!/bin/sh
# Build the Python binding, write the facade's answers for the project-authored
# general-path and container fixtures, and run the binding's tests against
# them. The array comparisons need numpy; without it they are skipped and this
# script says so.
set -eu

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
python=${PYTHON:-python3}
if [ -n "${PYTHON:-}" ]; then
  # Build the extension for the interpreter that runs the tests.
  PYO3_PYTHON=$PYTHON
  export PYO3_PYTHON
fi

cleanup_target=false
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$(mktemp -d "${TMPDIR:-/tmp}/emuella-j2k-python.XXXXXX")
  cleanup_target=true
fi
export CARGO_TARGET_DIR
output=$(mktemp -d "${TMPDIR:-/tmp}/emuella-j2k-python-tests.XXXXXX")
if [ "$cleanup_target" = true ]; then
  trap 'rm -rf -- "$CARGO_TARGET_DIR" "$output"' EXIT HUP INT TERM
else
  trap 'rm -rf -- "$output"' EXIT HUP INT TERM
fi

cargo build --manifest-path "$repository_root/Cargo.toml" --locked -p emuella-j2k-python
suffix=$("$python" -c 'import sysconfig; print(sysconfig.get_config_var("EXT_SUFFIX"))')
mkdir -p "$output/module"
cp "$CARGO_TARGET_DIR/debug/libemuella_j2k.so" "$output/module/emuella_j2k$suffix"

cargo run --manifest-path "$repository_root/Cargo.toml" --locked \
  -p emuella-j2k-test-support --example python_binding_fixtures -- "$output/fixtures"

if "$python" -c 'import numpy' 2>/dev/null; then
  echo "Python binding tests: numpy present; array comparisons run"
else
  echo "Python binding tests: numpy absent; array comparisons are skipped"
fi
env PYTHONDONTWRITEBYTECODE=1 PYTHONPATH="$output/module" \
  EMUELLA_PYTHON_FIXTURES="$output/fixtures" \
  "$python" -B -m unittest discover \
  -s "$repository_root/crates/emuella-j2k-python/tests" -p 'test_*.py' -v
