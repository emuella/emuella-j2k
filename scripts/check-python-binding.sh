#!/bin/sh
# Build the Python binding, write the facade's answers for the project-authored
# general-path and container fixtures, and run the binding's tests against
# them and, over JPIP, against the command-line program. PYTHON names the
# interpreter, python3 by default. Interpreters given as arguments take its
# place, and each runs the tests of the one build, which is for the stable ABI.
# Each needs numpy: the package requires it, and no array comparison is skipped.
set -eu

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
if [ "$#" -gt 0 ] || [ -n "${PYTHON:-}" ]; then
  [ "$#" -gt 0 ] || set -- "$PYTHON"
  # PyO3 asks this one about the system that it builds for.
  PYO3_PYTHON=$1
  export PYO3_PYTHON
else
  set -- python3
fi

for python do
  if ! "$python" -c 'import numpy'; then
    echo "Python binding tests: $python cannot import numpy, which they need." >&2
    echo "Install it there, or name an interpreter that has it; see CONTRIBUTING.md." >&2
    exit 1
  fi
done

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

cargo build --manifest-path "$repository_root/Cargo.toml" --locked \
  -p emuella-j2k-python -p emuella-j2k-cli
# What Cargo calls the library depends on the system, and so does the name by
# which every version of Python finds an extension for the stable ABI. Git's
# shell is the one that runs this on Windows.
case $(uname -s) in
  MINGW* | MSYS*) library=emuella_j2k.dll module=emuella_j2k.pyd program=emuella-j2k.exe ;;
  *) library=libemuella_j2k.so module=emuella_j2k.abi3.so program=emuella-j2k ;;
esac
mkdir -p "$output/module"
cp "$CARGO_TARGET_DIR/debug/$library" "$output/module/$module"

cargo run --manifest-path "$repository_root/Cargo.toml" --locked \
  -p emuella-j2k-test-support --example python_binding_fixtures -- "$output/fixtures"

failed=0
for python do
  numpy_version=$("$python" -c 'import numpy; print(numpy.__version__, end="")')
  echo "Python binding tests: $("$python" --version), numpy $numpy_version"
  env PYTHONDONTWRITEBYTECODE=1 PYTHONPATH="$output/module" \
    EMUELLA_PYTHON_FIXTURES="$output/fixtures" \
    EMUELLA_PYTHON_PROGRAM="$CARGO_TARGET_DIR/debug/$program" \
    "$python" -B -m unittest discover \
    -s "$repository_root/crates/emuella-j2k-python/tests" -p 'test_*.py' -v || failed=1
done
exit "$failed"
