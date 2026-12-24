#!/bin/sh
# Run the C interface, its tests and its C and C++ consumers under a sanitiser,
# with the Rust code instrumented too.
#
#   scripts/check-c-api-sanitised.sh [address|thread]
#
# The instrumentation is unstable in rustc, so this needs a nightly toolchain,
# `rust-src` for the thread sanitiser, and Clang. EMUELLA_SANITISER_TOOLCHAIN
# names another toolchain than `nightly`. It is no part of the canonical check.
set -eu

sanitiser=${1:-address}
toolchain=${EMUELLA_SANITISER_TOOLCHAIN:-nightly}
repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
crate="$repository_root/crates/emuella-j2k-capi"
host=$(rustc "+$toolchain" -vV | sed -n 's/^host: //p')

case "$sanitiser" in
  address)
    # The standard library has no instrumentation of its own, and its calls to
    # the allocator and to memory functions are seen all the same.
    set --
    consumer_flags="-fsanitize=address,undefined -fno-sanitize-recover=undefined"
    ;;
  thread)
    # Its synchronisation must be seen, or races are reported that are none.
    set -- -Zbuild-std
    consumer_flags=-fsanitize=thread
    ;;
  *)
    echo "usage: $0 [address|thread]" >&2
    exit 2
    ;;
esac

output=$(mktemp -d "${TMPDIR:-/tmp}/emuella-j2k-capi-$sanitiser.XXXXXX")
trap 'rm -rf -- "$output"' EXIT HUP INT TERM
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$output/target"}
RUSTFLAGS="-Zsanitizer=$sanitiser -Cdebug-assertions -Coverflow-checks"
export CARGO_TARGET_DIR RUSTFLAGS CARGO_PROFILE_RELEASE_DEBUG=line-tables-only

# The target is named so that build scripts are not instrumented.
sanitised() {
  command=$1
  shift
  cargo "+$toolchain" "$command" --manifest-path "$crate/Cargo.toml" --release --locked \
    --target "$host" "$@"
}

# The fixtures live as long as the process. The consumers and the fuzz targets of
# the interface are what looks for leaks.
ASAN_OPTIONS=detect_leaks=0
export ASAN_OPTIONS
sanitised build --lib "$@"
sanitised test --lib "$@"
sanitised run --example generate-native-fixture "$@" -- "$output"
fixture="$output/rgb-mct-256x192.j2k"
# The consumers ask for storage that no allocator has, which the sanitisers stop
# at unless they are told to refuse it.
ASAN_OPTIONS=allocator_may_return_null=1
TSAN_OPTIONS=allocator_may_return_null=1
export TSAN_OPTIONS
library="$CARGO_TARGET_DIR/$host/release/libemuella_j2k_capi.a"
for language in c cc; do
  case "$language" in
    c) compiler=clang; standard=-std=c11 ;;
    cc) compiler=clang++; standard=-std=c++17 ;;
  esac
  consumer="$output/consumer-$language"
  # shellcheck disable=SC2086 # The flags are words.
  "$compiler" "$standard" -g -O1 $consumer_flags \
    -I"$crate/tests/native/sanitised" -I"$crate/include" \
    "$crate/tests/native/consumer.$language" "$library" -ldl -pthread -lm -o "$consumer"
  "$consumer" "$fixture" "$output"
done
echo "The C interface passed under the $sanitiser sanitiser."
