"""Write, inspect and unpack the archives of the command line and the C library.

An archive has one folder, named after what it holds, the version and the target:
a `.tar.gz` file on Linux and a `.zip` file on Windows. `inspect` accepts it only
when its members are exactly the declared ones, byte for byte. The public-file
policy applies to each member; one that the policy has no rule for, such as a
program, is admitted by the hash of what the build left, and not by its name.
"""

from __future__ import annotations

import contextlib
import gzip
import io
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import zipfile
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

from package_legal_policy import notice_errors
from public_tree_policy import content_policy_errors, sha256_bytes

ROOT = Path(__file__).resolve().parent.parent
WINDOWS = sys.platform == "win32"
SUFFIX = ".zip" if WINDOWS else ".tar.gz"
RUST_NOTICES = "RUST-LIBRARY-NOTICES.html"
# The 0.1.0 application crates and their implementation dependencies, in
# registry order. The four Cargo adapters and test helper stay out of this set.
RUST = (
    "emuella-j2k-accel", "emuella-j2k-container", "emuella-j2k-icc",
    "emuella-j2k-tier1", "emuella-jpip",
    "emuella-j2k-ht", "emuella-j2k-transform",
    "emuella-j2k-codestream",
    "emuella-j2k-core",
    "emuella-j2k",
    "emuella-jpip-http",
)


class ReleaseError(Exception):
    """A package that cannot be built, or is not what it should be."""


@dataclass(frozen=True)
class Contents:
    """What an archive holds, by the path of each file in its folder."""

    name: str
    files: dict[str, bytes]
    # Members that the public-file policy refuses by name or content.
    exceptions: frozenset[str]
    programs: frozenset[str] = frozenset()


def run(command: list[object], **options) -> subprocess.CompletedProcess:
    print("+", *command, flush=True)
    result = subprocess.run([str(word) for word in command], check=False, **options)
    if result.returncode:
        raise ReleaseError(f"{command[0]} ended with status {result.returncode}")
    return result


def answer(command: list[object], **options) -> str:
    return run(command, stdout=subprocess.PIPE, encoding="utf-8", **options).stdout.strip()


def revision() -> str:
    """Bind packages to a clean checkout, including on a developer's machine."""
    commit, tree = answer(["git", "rev-parse", "HEAD", "HEAD^{tree}"], cwd=ROOT).splitlines()
    if commit != os.environ.get("GITHUB_SHA", commit):
        raise ReleaseError("checkout differs from GITHUB_SHA")
    if answer(["git", "status", "--porcelain"], cwd=ROOT):
        raise ReleaseError("packaging needs a clean checkout")
    print(f"Release source {commit} tree {tree}", flush=True)
    return commit


def build(package: str) -> Path:
    """Build a package of the workspace for release, and return where it was built."""
    run(["cargo", "build", "--release", "--locked", "-p", package], cwd=ROOT)
    return target_directory() / "release"


def target_directory() -> Path:
    return (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()


def folder_name(product: str) -> str:
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    lines = answer(["rustc", "-vV"], cwd=ROOT).splitlines()
    host = next(line.removeprefix("host: ") for line in lines if line.startswith("host: "))
    return f"{product}-{manifest['workspace']['package']['version']}-{host}"


def legal_files(crate: str) -> dict[str, bytes]:
    """The licences and notices that go with what was compiled from a crate."""
    project = ROOT / "crates" / crate
    sources = {
        "LICENSE-APACHE-2.0": ROOT / "LICENSE",
        # Where NOTICE and THIRD_PARTY.md say that it is.
        "LICENSES/OpenJPH-BSD-2-Clause.txt": ROOT / "LICENSES/OpenJPH-BSD-2-Clause.txt",
        "NOTICE": ROOT / "NOTICE",
        "THIRD_PARTY.md": ROOT / "THIRD_PARTY.md",
        "THIRD_PARTY_DEPENDENCIES.md": project / "THIRD_PARTY_DEPENDENCIES.md",
        # The toolchain's own notices for the standard library, which is compiled in.
        RUST_NOTICES: Path(answer(["rustc", "--print", "sysroot"], cwd=ROOT))
        / "share/doc/rust/COPYRIGHT-library.html",
    }
    for path in sorted((project / "THIRD_PARTY_LICENSES").rglob("*")):
        if path.is_file():
            sources[path.relative_to(project).as_posix()] = path
    return {name: path.read_bytes() for name, path in sources.items()}


def write_archive(contents: Contents, directory: Path) -> Path:
    """Write an archive whose bytes depend only on the contents and the commit."""
    directory.mkdir(parents=True, exist_ok=True)
    archive = directory / f"{contents.name}{SUFFIX}"
    date = int(answer(["git", "log", "-1", "--format=%ct"], cwd=ROOT))
    members = [
        (f"{contents.name}/{name}", 0o755 if name in contents.programs else 0o644, content)
        for name, content in sorted(contents.files.items())
    ]
    if WINDOWS:
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as output:
            for name, mode, content in members:
                member = zipfile.ZipInfo(name, time.gmtime(date)[:6])
                member.compress_type = zipfile.ZIP_DEFLATED
                member.external_attr = (stat.S_IFREG | mode) << 16
                output.writestr(member, content)
        return archive
    with (
        archive.open("wb") as stream,
        gzip.GzipFile(filename="", fileobj=stream, mode="wb", mtime=0) as compressed,
        tarfile.open(fileobj=compressed, mode="w") as output,
    ):
        for name, mode, content in members:
            member = tarfile.TarInfo(name)
            member.size, member.mode, member.mtime = len(content), mode, date
            output.addfile(member, io.BytesIO(content))
    return archive


def members_of(archive: Path) -> Iterator[tuple[str, bytes | None, int]]:
    """The name, content and mode of each member; no content unless it is a plain file."""
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as opened:
            for info in opened.infolist():
                mode = info.external_attr >> 16
                plain = not info.is_dir() and stat.S_IFMT(mode) in {0, stat.S_IFREG}
                yield info.filename, opened.read(info) if plain else None, mode
        return
    with tarfile.open(archive, mode="r:gz") as opened:
        for member in opened:
            source = opened.extractfile(member) if member.isreg() else None
            yield member.name, source.read() if source else None, member.mode


def inspect(archive: Path, contents: Contents) -> list[str]:
    """Say how an archive differs from what it should be; an empty list accepts it."""
    exceptions = {
        PurePosixPath(name): sha256_bytes(contents.files[name]) for name in contents.exceptions
    }
    errors: list[str] = []
    found: set[str] = set()
    notices: dict[str, bytes] = {}
    try:
        for member, content, mode in members_of(archive):
            folder, _, name = member.partition("/")
            if folder != contents.name or name not in contents.files:
                errors.append(f"undeclared member: {member!r}")
                continue
            if name in found:
                errors.append(f"repeated member: {name}")
            found.add(name)
            if content is None:
                errors.append(f"not a plain file: {name}")
                continue
            if PurePosixPath(name).name == "NOTICE":
                notices[name] = content
            if content != contents.files[name]:
                errors.append(f"content differs: {name}")
            if bool(mode & stat.S_IXUSR) != (name in contents.programs):
                errors.append(f"wrong permission to execute: {name}")
            errors += content_policy_errors(
                PurePosixPath(name), content, hash_exceptions=exceptions
            )
    except (OSError, tarfile.TarError, zipfile.BadZipFile, EOFError) as error:
        errors.append(f"unreadable: {error}")
    errors += [f"missing member: {name}" for name in sorted(set(contents.files) - found)]
    errors += notice_errors(notices, found)
    return [f"{archive.name}: {error}" for error in errors]


def package(contents: Contents, evidence: Path) -> Path:
    """Write and inspect an archive, and record its hash and those of its members."""
    archive = write_archive(contents, evidence / "dist")
    if errors := inspect(archive, contents):
        raise ReleaseError("\n".join(errors))
    listed = [(name, content) for name, content in sorted(contents.files.items())]
    (evidence / "members-SHA256SUMS").write_text(
        "".join(f"{sha256_bytes(content)}  {name}\n" for name, content in listed),
        encoding="utf-8",
    )
    (evidence / "SHA256SUMS").write_text(
        f"{sha256_bytes(archive.read_bytes())}  dist/{archive.name}\n", encoding="utf-8"
    )
    return archive


@contextlib.contextmanager
def clean_place() -> Iterator[Path]:
    """An empty folder outside the repository, with a space in its name."""
    place = Path(tempfile.mkdtemp(prefix="emuella release ")).resolve()
    try:
        if place.is_relative_to(ROOT):
            raise ReleaseError(f"the clean place {place} is inside the repository")
        yield place
    finally:
        shutil.rmtree(place, ignore_errors=True)


def clean_environment() -> dict[str, str]:
    """This environment without what could lead a tool back to the build."""
    prefixes = ("CARGO", "RUST", "PYTHON", "PYO3", "PKG_CONFIG", "LD_", "EMUELLA", "VIRTUAL_ENV")
    names = {"CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "LIBRARY_PATH", "INCLUDE", "LIB"}
    return {
        name: value
        for name, value in os.environ.items()
        if not name.upper().startswith(prefixes) and name.upper() not in names
    }


def unpack(archive: Path, contents: Contents, place: Path) -> Path:
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as opened:
            opened.extractall(place)
    else:
        with tarfile.open(archive, mode="r:gz") as opened:
            opened.extractall(place, filter="data")
    return place / contents.name


def main(
    make, description: str, argument: str = "EVIDENCE_DIRECTORY", more: str | None = None
) -> int:
    """Run a packaging script, whose optional argument is a directory.

    With `more`, any number of others can follow, and `make` takes a list of them.
    """
    sys.dont_write_bytecode = True
    if (len(sys.argv) > 2 and not more) or sys.argv[1:2] in (["-h"], ["--help"]):
        others = f" [{more}...]" if more else ""
        print(f"usage: {Path(sys.argv[0]).name} [{argument}{others}]\n\n{description}")
        return 0 if len(sys.argv) == 2 else 2
    try:
        chosen = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else None
        make(chosen, sys.argv[2:]) if more else make(chosen)
    except (OSError, ReleaseError) as error:
        print(f"packaging failed: {error}", file=sys.stderr)
        return 1
    return 0


def evidence_directory(chosen: Path | None, product: str, *more: list[object]) -> Path:
    """Where the evidence goes, with the versions of the tools that make the package."""
    evidence = chosen or ROOT / "target/release-evidence" / product
    evidence.mkdir(parents=True, exist_ok=True)
    source = revision()
    commands: list[list[object]] = [["rustc"], ["cargo"], *more]
    tools = [answer([*command, "--version"], cwd=ROOT) for command in commands]
    (evidence / "tool-versions.txt").write_text(
        "\n".join([f"Source {source}", f"Python {sys.version}", *tools, ""]), encoding="utf-8"
    )
    return evidence
