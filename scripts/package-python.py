#!/usr/bin/env python3
"""Build and inspect the wheel and the source distribution, and use the wheel.

There is one wheel, for the stable ABI. Each Python that is named, or else the one
that runs this, installs it in an environment of its own, and the binding's tests
run against it from a clean place. The source distribution is built again to a
wheel, and `check-python-distributions.py` inspects all three. This needs maturin
beside the Python that runs it. Nothing is published.
"""

from __future__ import annotations

import os
import shutil
import sys
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402

CRATE = release.ROOT / "crates/emuella-j2k-python"
# What Cargo calls the extension depends on the system.
EXTENSION = {"win32": "emuella_j2k.dll", "darwin": "libemuella_j2k.dylib"}.get(
    sys.platform, "libemuella_j2k.so"
)
# The names by which every version of Python finds one for the stable ABI.
MEMBER = f"emuella_j2k/emuella_j2k{'.pyd' if release.WINDOWS else '.abi3.so'}"
PIP = ["-m", "pip", "--disable-pip-version-check"]
# Names the package that the tests are to import, and what they need beside it.
IDENTITY = """\
import importlib.metadata, pathlib, sys
import emuella_j2k, numpy
place = pathlib.Path(emuella_j2k.__file__).resolve()
assert place.is_relative_to(pathlib.Path(sys.prefix).resolve()), place
assert emuella_j2k.version() == importlib.metadata.version("emuella-j2k")
print(f"emuella-j2k {emuella_j2k.version()} and numpy {numpy.__version__} for Python {sys.version}")
"""


def one(directory: Path, pattern: str) -> Path:
    found = sorted(directory.glob(pattern))
    if len(found) != 1:
        raise release.ReleaseError(f"expected one {pattern} file in {directory}, not {len(found)}")
    return found[0]


def install(base: str, wheel: Path, place: Path, environment: dict[str, str]) -> Path:
    """Install the wheel, and the numpy that it asks for, in an environment of its own."""
    release.run([base, "-m", "venv", place], env=environment)
    python = place / ("Scripts/python.exe" if release.WINDOWS else "bin/python")
    wanted = ["--require-hashes", "-r", CRATE / "tests/requirements.txt"]
    release.run([python, *PIP, "install", "--no-deps", "--only-binary", ":all:", *wanted],
                env=environment)
    release.run([python, *PIP, "install", "--no-index", "--no-deps", wheel], env=environment)
    release.run([python, *PIP, "check"], env=environment)
    return python


def use(python: Path, place: Path, environment: dict[str, str]) -> str:
    """Run the binding's tests against the installed package."""
    identity = release.answer([python, "-I", "-c", IDENTITY], cwd=place, env=environment)
    release.run([python, "-I", "-B", "-m", "unittest", "discover", "-s", place / "tests",
                 "-p", "test_*.py"],
                cwd=place, env=environment | {"EMUELLA_PYTHON_FIXTURES": str(place / "fixtures")})
    return identity


def make(chosen: Path | None, pythons: list[str]) -> None:
    evidence = release.evidence_directory(
        chosen, "python", [sys.executable, "-m", "pip"], [sys.executable, "-m", "maturin"]
    )
    distributions, rebuilt = evidence / "dist", evidence / "rebuilt"
    if any(directory.exists() for directory in (distributions, rebuilt)):
        raise release.ReleaseError(f"{evidence} has distributions already; remove them first")
    manifest = ["--manifest-path", CRATE / "Cargo.toml", "--out", distributions]
    release.run([sys.executable, "-m", "maturin", "build", "--release", "--locked",
                 "--interpreter", sys.executable, *manifest], cwd=release.ROOT)
    release.run([sys.executable, "-m", "maturin", "sdist", *manifest], cwd=release.ROOT)
    inspection = [
        sys.executable, release.ROOT / "scripts/check-python-distributions.py",
        "--dist-dir", distributions, "--evidence-dir", evidence, "--wheel-binary-member", MEMBER,
        "--wheel-binary", release.target_directory() / "release" / EXTENSION,
    ]
    release.run(inspection)

    environment = release.clean_environment()
    with release.clean_place() as place:
        release.run(["cargo", "run", "--release", "--locked", "-p", "emuella-j2k-test-support",
                     "--example", "python_binding_fixtures", "--", place / "fixtures"],
                    cwd=release.ROOT)
        shutil.copytree(CRATE / "tests", place / "tests")
        identities = []
        for number, base in enumerate(pythons or [sys.executable]):
            python = install(base, one(distributions, "*.whl"), place / f"python {number}",
                             environment)
            identities.append(use(python, place, environment))
        (evidence / "installed-wheel.txt").write_text(
            "".join(f"{identity}\n" for identity in identities), encoding="utf-8"
        )
        # The build of the source distribution shares nothing with the first.
        target = place / "target"
        release.run([sys.executable, *PIP, "wheel", "--no-cache-dir", "--no-deps", "--wheel-dir",
                     rebuilt, one(distributions, "*.tar.gz")],
                    env=os.environ | {"CARGO_TARGET_DIR": str(target)})
        release.run([*inspection, "--rebuilt-wheel-dir", rebuilt,
                     "--rebuilt-wheel-binary", target / "release" / EXTENSION])
    print(f"Python: {one(distributions, '*.whl').name} passed:", *identities, sep="\n")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__, more="PYTHON"))
