# Emuella 0.1.0 draft release notes

**Unreleased.** This is the proposed first release. The files below are
local candidates. There is no release tag or registry installation to use.

Emuella reads and writes JPEG 2000 and HTJ2K. Use the
[Rust facade](getting-started.md) for an in-memory round trip, positioned
reads for repeated windows, or the [command line](command-line.md) for
files. Choose native components to preserve sample values or rendered
output for display. Check the [profiles](supported-profiles.md) for the
input, operation and output together. Inspection alone cannot predict
whether all packets will decode.

## Proposed scope

| Product | Intended use and limits |
|---|---|
| Rust sources | `emuella-j2k` and `emuella-jpip` for applications. Rust 1.97.1 minimum. Both default to `std` and support narrower builds without defaults. Optional facade features `parallel` and `simd` enable `std`. |
| JPIP HTTP | The documented blocking client and server in `emuella-jpip-http` are a [supported public Rust API for 0.1.x](application-api.md#jpip-http-decision). They use plain HTTP/1.1. |
| CLI | Default release build of `emuella-j2k`. The executable comes from `emuella-j2k-cli`. |
| C | Experimental ABI major zero. Match the header with the shared or static library. C11 and C++17 callers use the same ABI. |
| Python | Experimental `emuella-j2k` distribution. One `cp310-abi3` wheel per platform for regular CPython 3.10–3.14 with [NumPy](python-binding.md#numpy). Excludes free-threaded builds and PyPy. The source archive requires a separate build. |
| WebAssembly | Private experimental [bundle](wasm.md) for local use. Scalar, single-threaded, without JPIP. No npm or other public distribution proposed. |

The native binary candidates target **x86-64 Linux GNU and Windows MSVC**.
Check the measured glibc requirements and the wheel tag for Linux.
Windows needs the Visual C++ runtime. See [binary packages](releasing.md#binary-packages)
for discovery and runtime checks. Processor tests on Arm establish no Arm
binary distribution. Other operating systems remain outside this proposal.

## Try the local candidates

Use trusted files from one verified build. Compare their SHA-256 values
with the build record first. Keep the licences, notices and dependency
inventories with the files. The examples use Linux x86-64. Run the binary
examples in a fresh directory outside a source checkout, with the named
archives or wheel in that directory.

### Rust

From the matching clean checkout, set `ARCHIVES` to the directory containing
the complete set of verified `.crate` files. With the toolchains and Cargo
cache from [release preparation](releasing.md), run the packaged
[8 × 8 example](getting-started.md) and JPIP consumer offline.

```sh
python3 scripts/use-crates.py "$ARCHIVES"
```

For a local application, put the verified checkout in `source` and the
application in a sibling directory. Use this dependency in the application's
`Cargo.toml`. Keep the checkout pinned to the verified commit. The version
alone cannot distinguish source builds.

```toml
[dependencies]
emuella-j2k = { path = "../source/crates/emuella-j2k", version = "=0.1.0" }
```

Copy the [example](getting-started.md) into `src/main.rs` and run
`cargo run --offline`. It checks the image geometry and every decoded sample.

### CLI

This makes an 8 × 8 greyscale PGM, writes a lossless JP2, reports the
metadata and compares the entire decoded PGM with its input.

```sh
tar -xzf emuella-j2k-0.1.0-x86_64-unknown-linux-gnu.tar.gz
cli=./emuella-j2k-0.1.0-x86_64-unknown-linux-gnu/emuella-j2k
python3 -c 'import sys; sys.stdout.buffer.write(b"P5\n8 8\n255\n" + bytes(range(64)))' > grey.pgm
"$cli" encode grey.pgm grey.jp2
"$cli" info --json grey.jp2
"$cli" decode grey.jp2 result.pgm
cmp grey.pgm result.pgm
```

### C shared library

Use a C11 compiler and `pkg-config`. The program checks the package version
and ABI major. The loader looks in the unpacked directory for this run.

```sh
tar -xzf emuella-j2k-capi-0.1.0-x86_64-unknown-linux-gnu.tar.gz
lib=./emuella-j2k-capi-0.1.0-x86_64-unknown-linux-gnu/lib
cat > version.c <<'C'
#include <emuella_j2k.h>
#include <string.h>

int main(void) {
    return emuella_j2k_abi_version() != 0 ||
           strcmp(emuella_j2k_package_version(), "0.1.0") != 0;
}
C
flags=$(PKG_CONFIG_PATH= PKG_CONFIG_LIBDIR="$lib/pkgconfig" pkg-config --cflags --libs emuella-j2k-capi)
cc -std=c11 version.c $flags -o version
LD_LIBRARY_PATH="$lib" ./version
```

### Python wheel

Use regular CPython 3.14 with `venv`. Only NumPy comes from the package
index. The local wheel in this example targets glibc 2.34 or later.

```sh
python3.14 -m venv .venv
.venv/bin/python -m pip install --only-binary=:all: numpy==2.3.2
.venv/bin/python -m pip install --no-index --no-deps ./emuella_j2k-0.1.0-cp310-abi3-manylinux_2_34_x86_64.whl
.venv/bin/python -I - <<'PY'
import emuella_j2k as j2k
import numpy as np

assert j2k.version() == "0.1.0"
grey = np.arange(64, dtype=np.uint8).reshape(8, 8)
data = j2k.Encoder().encode(grey)
np.testing.assert_array_equal(j2k.Decoder(data).decode().planes[0], grey)
PY
```

Building `emuella_j2k-0.1.0.tar.gz` requires the Rust toolchain with its
standard library notices and the Python build backend. Follow the
[source rebuild checks](releasing.md#binary-packages) for that separate wheel.

## Moving from a source checkout

No specialised decode operation is deprecated. Keep working calls and
pin the full source revision or the exact package files. When upgrading
from an older checkout, compare results, refusals and resource limits.

- Prefer the facade over direct imports from implementation crates. For
  [repeated raw reads](rust-api.md#moving-an-existing-call), use
  `SourceDecoder` for HT or classic data. The reusable `Part1SourceIndex`
  accepts classic data only.
- For display, size each channel from its [rendered description](application-api.md#choose-a-rust-operation).
  Python and WebAssembly default to components. Rust `decode` and the CLI
  default to rendering. Review [allocation errors](error-handling.md#changed-error-variants)
  separately from malformed input.
- Rebuild C callers with the matching header and library. Install each
  Python wheel in a clean environment. Keep the generated WebAssembly,
  JavaScript and TypeScript declarations together.

## Interoperability limits

These are [bounded comparisons](interop-probes.md). They establish no
general JPEG 2000, HTJ2K, JP2 or JPIP conformance.

- HT precision, region coding and mixed blocks can give different samples
  or refusals in [other readers](ht-interoperability.md). Test the target
  reader and settings before exchanging files.
- Part 2 transform, quantisation and masking support varies. Selected
  static JPX layers and compositions have independent evidence. Animation
  and presentation threads lack it. Colour measurements give no general
  error bound.
- Some [JPP requests](jpip-qualification.md) worked between independent
  peers. Discovery and reconstruction can fail in either direction.
  JPT and changed targets lack independent confirmation. A complete
  reply can still lack dimensions or enough data to rebuild an image.

## Before publication

Review the [0.1.x compatibility scope and dependency order](application-api.md#proposed-first-release-policy)
and select the packages and platforms explicitly. Recheck the registry
baseline and [qualify the exact files](releasing.md) on the selected
reviewed revision. A new commit, toolchain, lockfile, feature set, target,
package contents or rebuild needs fresh evidence for that candidate,
including the hosted dry run. Approval to publish is separate.
