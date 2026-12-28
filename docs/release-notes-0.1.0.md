# Emuella 0.1.0

Emuella reads and writes JPEG 2000 and HTJ2K. Use the
[Rust facade](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/getting-started.md)
for an in-memory round trip, positioned reads for repeated windows, or the
[command line](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/command-line.md) for
files. Choose native components to preserve sample values or rendered
output for display. Check the
[profiles](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/supported-profiles.md) for the
input, operation and output together. Inspection alone cannot predict
whether all packets will decode.

## Installation

Use crates.io for Rust and PyPI for Python. Download the command line
and C library separately from the assets on this release. The prebuilt
binaries target **x86-64 Linux GNU** with glibc 2.34 or later and
**x86-64 Windows MSVC** with the Universal CRT and Visual C++ runtime.
These are runtime requirements. Minimum operating system versions have
not been tested. Arm testing covers source builds only.

| Platform | Command line | Experimental C library |
| --- | --- | --- |
| Linux | `emuella-j2k-0.1.0-x86_64-unknown-linux-gnu.tar.gz` | `emuella-j2k-capi-0.1.0-x86_64-unknown-linux-gnu.tar.gz` |
| Windows | `emuella-j2k-0.1.0-x86_64-pc-windows-msvc.zip` | `emuella-j2k-capi-0.1.0-x86_64-pc-windows-msvc.zip` |

Keep the licences, notices and dependency inventories with the files.
Run the Linux archive examples in a fresh directory with the named
downloads. On Windows, extract the corresponding ZIP files.

### Rust

Use Rust 1.97.1 or later. Run `cargo new picture` and `cd picture`.
Add the entries you need under `[dependencies]` in `Cargo.toml`.

```toml
emuella-j2k = "=0.1.0"
emuella-jpip = "=0.1.0"
emuella-jpip-http = "=0.1.0"
```

Copy the [lossless JP2 example](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/getting-started.md)
into `src/main.rs` and run `cargo run`. It uses only `emuella-j2k`.
For a local server and client, use all three dependencies and the
[HTTP example](https://github.com/emuella/emuella-j2k/blob/v0.1.0/crates/emuella-jpip-http/README.md#serve-and-fetch-an-image).
The facade and protocol default to `std` and support narrower builds
without defaults. The facade's `parallel` and `simd` features enable `std`.
HTTP requires `std` and uses plain HTTP/1.1 without encryption or authentication.

### CLI

Run the extracted `emuella-j2k` or `emuella-j2k.exe` directly.
This Linux example makes an 8 × 8 greyscale PGM, writes a lossless JP2, reports the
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

Keep `include/emuella_j2k.h` with the matching shared and static libraries.
Use a C11 compiler and `pkg-config` for the example below. The program checks
the package version and ABI major. The loader looks in the unpacked directory
for this run.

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

For Windows, link `lib/emuella_j2k_capi.dll.lib` and put
`bin/emuella_j2k_capi.dll` alongside the executable. For static linking use
`lib/libemuella_j2k_capi.a` on Linux or `lib/emuella_j2k_capi.lib` on Windows.
See the [linking guide](https://github.com/emuella/emuella-j2k/blob/v0.1.0/crates/emuella-j2k-capi/README.md)
for the required system libraries.

### Python wheel

Use regular CPython 3.10–3.14 with
[NumPy](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/python-binding.md#numpy).
Each platform uses one `cp310-abi3` wheel across these versions.
PyPy and free-threaded builds are unsupported. This Linux example uses
CPython 3.14. On Windows, use `.venv\Scripts\python.exe` in the environment.

```sh
python3.14 -m venv .venv
.venv/bin/python -m pip install --only-binary=:all: emuella-j2k==0.1.0
.venv/bin/python -I - <<'PY'
import emuella_j2k as j2k
import numpy as np

assert j2k.version() == "0.1.0"
grey = np.arange(64, dtype=np.uint8).reshape(8, 8)
data = j2k.Encoder().encode(grey)
np.testing.assert_array_equal(j2k.Decoder(data).decode().planes[0], grey)
PY
```

Building `emuella_j2k-0.1.0.tar.gz` requires Rust and Cargo, the Rust
standard library notices, a native linker and the Python build backend.
Follow the [source build instructions](https://github.com/emuella/emuella-j2k/blob/v0.1.0/crates/emuella-j2k-python/README.md#build-from-source).

## Compatibility

The [0.1.x policy](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/application-api.md#01x-compatibility-policy)
covers the Rust facade, JPIP protocol, documented HTTP client and server,
and documented CLI. Allow extra members in CLI JSON. The eight other Rust
crates are implementation dependencies. The Cargo adapters, development
tools and WebAssembly bundle are outside this distribution.

C and Python are experimental. C11 and C++17 callers use **ABI major zero**
without a binary stability guarantee. The Python wheel's stable ABI concerns
the CPython runtime only.

## Moving from a source checkout

No specialised decode operation is deprecated. Keep working calls and
pin the full source revision or the exact package files. When upgrading
from an older checkout, compare results, refusals and resource limits.

- Replace Git or path dependencies with the versioned entries above. An
  older checkout may report the same package version. Prefer the facade
  over direct imports from implementation crates. For
  [repeated raw reads](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/rust-api.md#moving-an-existing-call), use
  `SourceDecoder` for HT or classic data. The reusable `Part1SourceIndex`
  accepts classic data only.
- For display, size each channel from its
  [rendered description](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/application-api.md#choose-a-rust-operation).
  Python defaults to components. Rust `decode` and the CLI default to
  rendering. Review [allocation errors](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/error-handling.md#changed-error-variants)
  separately from malformed input.
- Rebuild C callers with the matching header and library. Install each
  Python wheel in a clean environment.

## Interoperability limits

These are [bounded comparisons](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/interop-probes.md). They establish no
general JPEG 2000, HTJ2K, JP2 or JPIP conformance.

- HT precision, region coding and mixed blocks can give different samples
  or refusals in [other readers](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/ht-interoperability.md). Test the target
  reader and settings before exchanging files.
- Part 2 transform, quantisation and masking support varies. Selected
  static JPX layers and compositions have independent evidence. Animation
  and presentation threads lack it. Colour measurements give no general
  error bound.
- Some [JPP requests](https://github.com/emuella/emuella-j2k/blob/v0.1.0/docs/jpip-qualification.md) worked between independent
  peers. Discovery and reconstruction can fail in either direction.
  JPT and changed targets lack independent confirmation. A complete
  reply can still lack dimensions or enough data to rebuild an image.
