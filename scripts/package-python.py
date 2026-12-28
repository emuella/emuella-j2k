#!/usr/bin/env python3
"""Build and inspect the wheel and the source distribution, and use the wheel.

There is one wheel, for the stable ABI. Each Python that is named, or else the one
that runs this, installs it in an environment of its own, and the binding's tests
run against it from a clean place. The source distribution is built again to a
wheel, and `check-python-distributions.py` inspects all three. This needs maturin
beside the Python that runs it. Nothing is published.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import sys
import tomllib
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
import release_runtime  # noqa: E402

CRATE = release.ROOT / "crates/emuella-j2k-python"
sys.path.insert(0, str(CRATE))
import emuella_build  # noqa: E402
# What Cargo calls the extension depends on the system.
EXTENSION = {"win32": "emuella_j2k.dll", "darwin": "libemuella_j2k.dylib"}.get(
    sys.platform, "libemuella_j2k.so"
)
# The names by which every version of Python finds one for the stable ABI.
MEMBER = f"emuella_j2k/emuella_j2k{'.pyd' if release.WINDOWS else '.abi3.so'}"
PIP = ["-m", "pip", "--disable-pip-version-check"]
# Run in the consumer interpreter, in the same process as the binding tests.
IDENTITY = """\
import hashlib, importlib.metadata, json, pathlib, sys, sysconfig, unittest
import emuella_j2k, emuella_j2k.emuella_j2k as native, numpy
package = importlib.metadata.distribution("emuella-j2k")
assert emuella_j2k.version() == package.version
assert sys.implementation.name == "cpython" and not sysconfig.get_config_var("Py_GIL_DISABLED")
for module, name, expected in ((emuella_j2k, "emuella_j2k/__init__.py", sys.argv[1]),
                               (native, sys.argv[2], sys.argv[3])):
    loaded = pathlib.Path(module.__file__).resolve()
    assert loaded.is_relative_to(pathlib.Path(sys.prefix).resolve()), loaded
    assert loaded == package.locate_file(name).resolve(), loaded
    assert hashlib.sha256(loaded.read_bytes()).hexdigest() == expected, loaded
suite = unittest.defaultTestLoader.discover("tests")
result = unittest.TextTestRunner().run(suite)
if not result.wasSuccessful() or result.testsRun == len(result.skipped):
    raise SystemExit("no successful binding tests")
print(json.dumps(dict(python=sys.version.split()[0], numpy=numpy.__version__,
                      version=package.version, extension=sys.argv[2], sha256=sys.argv[3],
                      tests=result.testsRun, skipped=len(result.skipped),
                      skip_reasons=sorted({reason for _, reason in result.skipped}))))
"""


def one(directory: Path, pattern: str) -> Path:
    found = sorted(directory.glob(pattern))
    if len(found) != 1:
        raise release.ReleaseError(f"expected one {pattern} file in {directory}, not {len(found)}")
    return found[0]


def readme_example() -> str:
    readme = (CRATE / "README.md").read_text(encoding="utf-8")
    examples = re.findall(r"^```python\n(.+?)\n```$", readme, re.MULTILINE | re.DOTALL)
    if len(examples) != 1:
        raise release.ReleaseError("expected one Python round trip in the package README")
    return examples[0]


def venv(base: str, place: Path, environment: dict[str, str]) -> Path:
    release.run([base, "-I", "-m", "venv", place], cwd=place.parent, env=environment)
    return place / ("Scripts/python.exe" if release.WINDOWS else "bin/python")


def install(base: str, wheel: Path, place: Path, environment: dict[str, str]) -> Path:
    """Install the wheel and its NumPy floor in a fresh environment."""
    python = venv(base, place, environment)
    wanted = ["--require-hashes", "-r", place.parent / "tests/requirements.txt"]
    release.run([python, *PIP, "install", "--no-deps", "--only-binary", ":all:", *wanted],
                cwd=place, env=environment)
    release.run([python, *PIP, "install", "--no-index", "--no-deps", wheel], cwd=place, env=environment)
    release.run([python, *PIP, "check"], cwd=place, env=environment)
    return python


def packaged_cli(place: Path) -> Path | None:
    """Use the just-tested CLI for the binding's loopback JPIP cross-checks."""
    if "EMUELLA_RELEASE_CLI" not in os.environ:
        return None
    evidence = Path(os.environ["EMUELLA_RELEASE_CLI"]).resolve()
    folder = release.folder_name("emuella-j2k")
    archive = evidence / "dist" / f"{folder}{release.SUFFIX}"
    program = "emuella-j2k.exe" if release.WINDOWS else "emuella-j2k"
    digest = release.sha256_bytes(archive.read_bytes())
    expected = f"{digest}  dist/{archive.name}"
    if (evidence / "SHA256SUMS").read_text("utf-8").strip() != expected:
        raise release.ReleaseError("CLI archive digest differs from its package evidence")
    members = [data for name, data, _ in release.members_of(archive)
               if name == f"{folder}/{program}"]
    if members != [(release.target_directory() / "release" / program).read_bytes()]:
        raise release.ReleaseError("CLI archive differs from the selected build")
    installed = place / program
    installed.write_bytes(members[0])
    installed.chmod(0o755)
    return installed


def use(wheel: Path, bases: list[str], place: Path, evidence: Path, label: str,
        cli: Path | None) -> None:
    """Bind each installation to the same archive and native library bytes."""
    digest = release.sha256_bytes(wheel.read_bytes())
    with zipfile.ZipFile(wheel) as archive:
        module = release.sha256_bytes(archive.read("emuella_j2k/__init__.py"))
        extension = release.sha256_bytes(archive.read(MEMBER))
        inspected = place / label / Path(MEMBER).name
        inspected.parent.mkdir()
        inspected.write_bytes(archive.read(MEMBER))
    runtime = release_runtime.inspect(inspected, evidence, label)
    if linux := re.search(r"-manylinux_2_(\d+)_", wheel.name):
        if tuple(map(int, runtime["glibc"][-1].split("."))) > (2, int(linux[1])):
            raise release.ReleaseError("glibc requirements exceed the declared platform tag")
    identities = []
    environment = release.clean_environment()
    for number, base in enumerate(bases):
        python = install(base, wheel, place / f"{label} {number}", environment)
        if release.sha256_bytes(wheel.read_bytes()) != digest:
            raise release.ReleaseError("the wheel changed during installation")
        running = environment | {"EMUELLA_PYTHON_FIXTURES": str(place / "fixtures")}
        if cli:
            running["EMUELLA_PYTHON_PROGRAM"] = str(cli)
        result = json.loads(release.answer(
            [python, "-I", "-B", "-c", IDENTITY, module, MEMBER, extension],
            cwd=place, env=running,
        ))
        release.run([python, "-I", "-B", "-c", readme_example()], cwd=place, env=environment)
        result["wheel_sha256"] = digest
        if cli:
            result["cli_sha256"] = release.sha256_bytes(cli.read_bytes())
        identities.append(result)
        print(label, result)
    if label == "wheel" and os.environ.get("GITHUB_ACTIONS") == "true":
        versions = [entry["python"].rsplit(".", 1)[0] for entry in identities]
        if sorted(versions) != ["3.10", "3.11", "3.12", "3.13", "3.14"]:
            raise release.ReleaseError(f"incomplete or duplicate CPython matrix: {versions}")
    (evidence / f"installed-{label}.txt").write_text(
        "".join(json.dumps(entry) + "\n" for entry in identities), "utf-8"
    )


def rebuild(source: Path, place: Path, rebuilt: Path) -> Path:
    """Use the source archive's PEP 517 backend with a fresh target and pinned tools."""
    target = place / "target"
    environment = release.clean_environment()
    builder = venv(sys.executable, place / "builder", environment)
    release.run([builder, *PIP, "install", "--only-binary", ":all:", "maturin==1.14.1"],
                env=environment, cwd=place)
    toolchain = tomllib.loads((release.ROOT / "rust-toolchain.toml").read_text("utf-8"))
    environment.update({key: os.environ[key] for key in ("RUSTUP_HOME", "CARGO_HOME")
                        if key in os.environ})
    environment.update(CARGO_TARGET_DIR=str(target), RUSTUP_TOOLCHAIN=toolchain["toolchain"]["channel"],
                       PATH=str(builder.parent) + os.pathsep + environment["PATH"])
    release.run([builder, *PIP, "wheel", "--no-build-isolation", "--no-cache-dir", "--no-deps",
                 "--no-index", "--wheel-dir", rebuilt, source], env=environment, cwd=place)
    return target / "release" / EXTENSION


def make(chosen: Path | None, pythons: list[str]) -> None:
    evidence = release.evidence_directory(
        chosen, "python", [sys.executable, "-m", "pip"], [sys.executable, "-m", "maturin"]
    )
    distributions, rebuilt = evidence / "dist", evidence / "rebuilt"
    if any(directory.exists() for directory in (distributions, rebuilt)):
        raise release.ReleaseError(f"{evidence} has distributions already; remove them first")
    manifest = ["--manifest-path", CRATE / "Cargo.toml", "--out", distributions]
    with emuella_build.rust_notices():
        release.run([sys.executable, "-m", "maturin", "build", "--release", "--locked",
                     "--interpreter", sys.executable, *manifest], cwd=release.ROOT)
    release.run([sys.executable, "-m", "maturin", "sdist", *manifest], cwd=release.ROOT)
    inspection = [
        sys.executable, release.ROOT / "scripts/check-python-distributions.py",
        "--dist-dir", distributions, "--evidence-dir", evidence, "--wheel-binary-member", MEMBER,
        "--wheel-binary", release.target_directory() / "release" / EXTENSION,
    ]
    release.run(inspection)

    with release.clean_place() as place:
        release.run(["cargo", "run", "--release", "--locked", "-p", "emuella-j2k-test-support",
                     "--example", "python_binding_fixtures", "--", place / "fixtures"],
                    cwd=release.ROOT)
        shutil.copytree(CRATE / "tests", place / "tests")
        cli = packaged_cli(place)
        use(one(distributions, "*.whl"), pythons or [sys.executable], place, evidence, "wheel", cli)
        binary = rebuild(one(distributions, "*.tar.gz"), place, rebuilt)
        release.run([*inspection, "--rebuilt-wheel-dir", rebuilt,
                     "--rebuilt-wheel-binary", binary])
        use(one(rebuilt, "*.whl"), [sys.executable], place, evidence, "rebuilt-wheel", cli)
    print(f"Python: {one(distributions, '*.whl').name} and independent rebuild passed")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__, more="PYTHON"))
