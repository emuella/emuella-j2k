"""Maturin backend with the building Rust toolchain's standard-library notices."""

from contextlib import contextmanager
from functools import wraps
import os
from pathlib import Path
import subprocess


@contextmanager
def rust_notices():
    """Expose the exact licence file to maturin only while building wheel metadata or bytes."""
    compiler = os.environ.get("RUSTC", "rustc")
    sysroot = subprocess.check_output(
        [compiler, "--print", "sysroot"], cwd=Path(__file__).parent, text=True
    ).strip()
    source = Path(sysroot) / "share/doc/rust/COPYRIGHT-library.html"
    data = source.read_bytes()
    if not data:
        raise ValueError(f"empty Rust library notices in {source}")
    destination = Path(__file__).with_name("RUST-LIBRARY-NOTICES.html")
    # Never overwrite or remove an existing file, including a concurrent build's.
    stream = destination.open("xb")
    try:
        with stream:
            stream.write(data)
        yield
    finally:
        destination.unlink()


def __getattr__(name):
    # Forward the installed maturin version's PEP 517 and PEP 660 hooks. The
    # source distribution carries this backend, so each rebuild uses its own Rust.
    import maturin

    hook = getattr(maturin, name)
    if name not in ("build_wheel", "build_editable", "prepare_metadata_for_build_wheel",
                    "prepare_metadata_for_build_editable"):
        return hook

    @wraps(hook)
    def with_notices(*args, **kwargs):
        with rust_notices():
            return hook(*args, **kwargs)

    return with_notices
