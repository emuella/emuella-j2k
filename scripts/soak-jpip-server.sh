#!/bin/sh
# Run the JPIP server under clients that do harm, for longer than the tests do:
#
#   sh scripts/soak-jpip-server.sh [SECONDS]
#
# SECONDS is 600 unless given. Everything stays on the loopback interface, and
# all of it is gone at the end. It prints how long clients that keep to the
# rules waited: alone, next to one client that keeps asking for tiles that the
# server does not have at hand, and next to every kind of harm at once.
set -eu

case "${1:-600}" in
  *[!0-9]* | 0) echo "usage: sh scripts/soak-jpip-server.sh [SECONDS]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
EMUELLA_SOAK_SECONDS=${1:-600} cargo test --locked --release \
  -p emuella-jpip-http --test soak -- --nocapture
