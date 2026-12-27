#!/bin/sh
# Run the actual C boundary from Rust, including Rust callbacks with the C ABI.
# Install miri and rust-src for the selected nightly toolchain.
set -eu
toolchain=${EMUELLA_MIRI_TOOLCHAIN:-nightly}
repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repository_root"
report=$(mktemp "${TMPDIR:-/tmp}/emuella-j2k-miri.XXXXXX")
trap 'rm -f -- "$report"' EXIT HUP INT TERM

run_cases() {
  # libtest accepts a stale filter, even if it selects nothing.
  cargo "+$toolchain" miri test --locked -p emuella-j2k-capi --lib \
    -- --exact --test-threads=1 "$@" >"$report" || { cat "$report"; exit 1; }
  cat "$report"
  grep -Fq "test result: ok. $# passed; 0 failed; 0 ignored;" "$report" || {
    echo "Expected $# passing C ABI tests under Miri." >&2
    exit 1
  }
}

# Check the helpers independently of the positioned callback's exposed address.
export MIRIFLAGS=-Zmiri-strict-provenance
run_cases \
  tests::invalid_null_outputs_are_rejected_without_ub \
  encode::tests::foreign_arrays_are_borrowed_only_with_a_valid_extent \
  encode::tests::a_writer_takes_bounded_pieces_in_order

# The production callback uses with_exposed_provenance_mut. Keep Miri's
# warning visible and its default checks enabled for these source journeys.
unset MIRIFLAGS
run_cases \
  tests::callback_failure_is_source_io_with_owned_diagnostic \
  tests::malformed_input_and_undersized_structures_are_rejected \
  tests::inspect_decode_copy_and_workspace_reuse_are_failure_atomic \
  tests::general_and_container_images_outlive_their_decoders
