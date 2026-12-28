# Emuella for Python

Read and write JPEG 2000 and HTJ2K images as NumPy arrays. Inspect a file,
decode a region or request rendered colour for display. The Python API is
**experimental**. Pin the version you test. The stable ABI in the wheel
name describes CPython compatibility only.

## Install

Use a fresh virtual environment with regular CPython 3.10–3.14. To install
version 0.1.0 from PyPI using a prebuilt wheel, run

```sh
python -m pip install --only-binary=:all: emuella-j2k==0.1.0
```

Each platform uses one `cp310-abi3` wheel across those interpreters.
Choose x86-64 Linux GNU with glibc 2.34 or later, or x86-64 Windows with
the Universal CRT and Visual C++ runtime. Free-threaded CPython and PyPy
are unsupported.

Pip installs NumPy separately. If your project pins NumPy, use a compatible
version for your interpreter. The lowest versions tested are 1.21.2 on
Linux and 1.21.3 on Windows for Python 3.10, 1.23.2 for 3.11, 1.26.0 for
3.12, 2.1.0 for 3.13 and 2.3.2 for 3.14.

## Try a lossless round trip

The distribution name uses a hyphen and the import uses an underscore.
This example makes an 8 × 8 greyscale image in memory, encodes it and
checks every decoded sample.

```python
import emuella_j2k as j2k
import numpy as np

assert j2k.version() == "0.1.0"
grey = np.arange(64, dtype=np.uint8).reshape(8, 8)
data = j2k.Encoder().encode(grey)
np.testing.assert_array_equal(j2k.Decoder(data).decode().planes[0], grey)
```

`decode()` returns component planes by default. Use `decode(mode="rendered")`
for display. See the [Python guide](https://github.com/emuella/emuella-j2k/blob/main/docs/python-binding.md)
for array formats, request limits and exceptions. Check the
[supported profiles](https://github.com/emuella/emuella-j2k/blob/main/docs/supported-profiles.md)
before relying on a particular input and output combination.

## Build from source

Install Rust and Cargo with a native linker and the Rust standard library
notices at `share/doc/rust/COPYRIGHT-library.html` under the Rust sysroot.
The tested build uses Rust 1.99.0, maturin 1.14.1 and CPython 3.13.
The source distribution includes the Emuella crates and build backend.
Pip needs access to the build requirements, including maturin, and Cargo
needs its dependencies cached or available to download.

```sh
python -m pip install --no-binary=emuella-j2k emuella-j2k==0.1.0
```

Keep the included licences, notices and dependency inventory with any
redistribution. Emuella uses Apache-2.0 and includes OpenJPH-derived
material under BSD-2-Clause.
