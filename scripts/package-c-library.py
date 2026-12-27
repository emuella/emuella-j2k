#!/usr/bin/env python3
"""Build and inspect the archive of the C library, and use it from a clean place.

The archive has the header, the shared and static libraries, a file for
`pkg-config` and the notices. The project's C11 and C++17 consumers are compiled
against the unpacked archive alone, with the options that its `pkg-config` file
gives, and run with each library. Nothing is published.
"""

from __future__ import annotations

import os
import re
import shlex
import shutil
import sys
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
import windows_compiler  # noqa: E402
import release_runtime  # noqa: E402

CRATE = release.ROOT / "crates/emuella-j2k-capi"
PC = "lib/pkgconfig/emuella-j2k-capi.pc"
PREVIOUS = "15123490ea87cfdb9e9b8d92535f4502cc6441d7"
SHARED = "bin/emuella_j2k_capi.dll" if release.WINDOWS else "lib/libemuella_j2k_capi.so"
# Each library of the build, by its place in the archive.
LIBRARIES = {
    "bin/emuella_j2k_capi.dll": "emuella_j2k_capi.dll",
    "lib/emuella_j2k_capi.dll.lib": "emuella_j2k_capi.dll.lib",
    "lib/emuella_j2k_capi.lib": "emuella_j2k_capi.lib",
} if release.WINDOWS else {
    "lib/libemuella_j2k_capi.so": "libemuella_j2k_capi.so",
    "lib/libemuella_j2k_capi.a": "libemuella_j2k_capi.a",
}
# What a program needs beside the static library, as
# `cargo rustc --lib --crate-type staticlib -- --print native-static-libs` lists it,
# without the C library itself.
SYSTEM_LIBRARIES = (
    ["kernel32", "ntdll", "userenv", "ws2_32", "dbghelp"] if release.WINDOWS
    else ["gcc_s", "util", "rt", "pthread", "m", "dl"]
)


def pkg_config_file(version: str) -> bytes:
    """A description that holds wherever the archive is unpacked."""
    # Visual Studio's linker takes the library of this name to import the DLL.
    library = "emuella_j2k_capi.dll" if release.WINDOWS else "emuella_j2k_capi"
    return f"""\
prefix=${{pcfiledir}}/../..
includedir=${{prefix}}/include
libdir=${{prefix}}/lib

Name: emuella-j2k-capi
Description: Experimental C ABI for JPEG 2000 and HTJ2K decode and encode
URL: https://github.com/emuella/emuella-j2k
Version: {version}
Cflags: -I${{includedir}}
Libs: -L${{libdir}} -l{library}
Libs.private: {' '.join(f'-l{name}' for name in SYSTEM_LIBRARIES)}
""".encode()


def expand(path: Path) -> dict[str, list[str]]:
    """An independent reading, for comparison with the discovery tool."""
    folder = str(path.parent).replace("\\", "/")
    variables = {"pcfiledir": re.sub(r"([ ()'\"])", r"\\\1", folder)}
    fields = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        line = re.sub(r"\$\{(\w+)\}", lambda match: variables[match[1]], line)
        if match := re.match(r"(\w+)=(.*)", line):
            variables[match[1]] = match[2]
        elif match := re.match(r"([\w.]+): *(.*)", line):
            fields[match[1]] = match[2]
    return {name: shlex.split(fields[name]) for name in ("Cflags", "Libs", "Libs.private")}


def same_flags(first: list[str], second: list[str]) -> bool:
    """Whether two lists of options are the same but for how a path is written."""
    def normal(flag: str) -> str:
        if flag[:2] in ("-I", "-L"):
            return flag[:2] + os.path.normcase(os.path.normpath(flag[2:]))
        return flag
    return [normal(flag) for flag in first] == [normal(flag) for flag in second]


def flags(folder: Path, environment: dict[str, str]) -> dict[str, list[str]]:
    """Only real pkg-config or pkgconf output may reach a consumer."""
    ours = expand(folder / PC)
    program = os.environ.get("PKG_CONFIG") or shutil.which("pkg-config") or shutil.which("pkgconf")
    if program is None:
        raise release.ReleaseError("pkg-config is needed to use the C library from its archive")
    environment = environment | {"PKG_CONFIG_LIBDIR": str((folder / PC).parent)}

    def ask(*options: str) -> list[str]:
        result = release.answer([program, *options, Path(PC).stem], env=environment)
        if release.WINDOWS:
            # Keep escapes for spaces, but normalise native path separators.
            result = re.sub(r"\\(?=[\w.-])", "/", result)
        return shlex.split(result)

    theirs = {"Cflags": ask("--cflags"), "Libs": ask("--libs")}
    static = ask("--static", "--libs")
    library = "-lemuella_j2k_capi.dll" if release.WINDOWS else "-lemuella_j2k_capi"
    if not (
        same_flags([f"-I{folder / 'include'}"], theirs["Cflags"])
        and same_flags([f"-L{folder / 'lib'}", library], theirs["Libs"])
        and same_flags(ours["Cflags"], theirs["Cflags"])
        and same_flags(ours["Libs"], theirs["Libs"])
        and same_flags(ours["Libs"] + ours["Libs.private"], static)
    ):
        raise release.ReleaseError(f"pkg-config reads {PC} differently: {theirs}, {static}")
    return theirs | {"Libs.private": static[len(theirs["Libs"]):]}


def run_consumer(program: Path, folder: Path, fixtures: Path, environment: dict, link: str) -> None:
    output = release.answer([program, fixtures / "rgb-mct-256x192.j2k", fixtures],
                            cwd=program.parent, env=environment)
    loaded = {Path(line[7:]).resolve() for line in output.splitlines() if line.startswith("loaded=")}
    expected = {(folder / SHARED).resolve()} if link == "shared" else set()
    if loaded != expected:
        raise release.ReleaseError(f"{program.name} loaded {loaded}, expected {expected}")
    print(f"{program.name} loaded {loaded}")


def use_on_linux(folder: Path, sources: dict[str, Path], place: Path, fixtures: Path) -> None:
    environment = release.clean_environment()
    options = flags(folder, environment)
    warnings = ["-Wall", "-Wextra", "-Werror", "-pthread"]
    links = {
        "shared": options["Libs"],
        "static": [folder / "lib/libemuella_j2k_capi.a", *options["Libs.private"]],
    }
    compilers = {"c": (os.environ.get("CC", "cc"), "-std=c11"),
                 "cc": (os.environ.get("CXX", "c++"), "-std=c++17")}
    for language, source in sources.items():
        compiler, standard = compilers[language]
        for link, libraries in links.items():
            program = place / f"consumer-{language}-{link}"
            release.run([compiler, standard, *warnings, *options["Cflags"], source, *libraries,
                         "-o", program], cwd=place, env=environment)
            # Only the program with the shared library is told where to find it.
            running = environment | {"LD_LIBRARY_PATH": str(folder / "lib")}
            run_consumer(program, folder, fixtures, running if link == "shared" else environment, link)


def use_on_windows(folder: Path, sources: dict[str, Path], place: Path, fixtures: Path) -> None:
    environment = windows_compiler.environment(release.clean_environment())
    compiler = shutil.which("cl", path=environment["PATH"])
    if compiler is None:
        raise release.ReleaseError("cl is not among the tools of Visual Studio")
    options = flags(folder, environment)

    def named(libraries: list[str]) -> list[str]:
        return [f"{flag[2:]}.lib" if flag.startswith("-l") else f"-libpath:{flag[2:]}"
                for flag in libraries]

    links = {"shared": named(options["Libs"]),
             "static": [folder / "lib/emuella_j2k_capi.lib", *named(options["Libs.private"])]}
    for language, source in sources.items():
        for link, libraries in links.items():
            program = place / f"consumer-{language}-{link}.exe"
            release.run([compiler, *windows_compiler.COMMON, *windows_compiler.LANGUAGES[language],
                         *options["Cflags"], source, f"-Fe:{program}", f"-Fo:{program}.obj",
                         "-link", *libraries], cwd=place, env=environment)
            running = environment | {"PATH": f"{folder / 'bin'}{os.pathsep}{environment['PATH']}"}
            run_consumer(program, folder, fixtures, running if link == "shared" else environment, link)


def check_symbols(library: Path, evidence: Path) -> None:
    if release.WINDOWS:
        listing = release_runtime.dumpbin(library, "-exports")
        symbols = re.findall(r"^ +\d+ +[0-9A-F]+ [0-9A-F]{8} (\S+)", listing, re.MULTILINE)
    else:
        listing = release.answer(["nm", "-D", "--defined-only", library])
        symbols = [line.split()[-1] for line in listing.splitlines()]
    allowed = (CRATE / "exported-symbols.txt").read_text("utf-8").split()
    if not symbols or sorted(symbols) != sorted(allowed):
        raise release.ReleaseError(f"unexpected exports: {sorted(set(symbols) ^ set(allowed))}")
    (evidence / "exports.txt").write_text("\n".join(sorted(symbols)) + "\n", "utf-8")


def consumers(place: Path, previous: bool) -> dict[str, Path]:
    """Use only the selected consumers, their helpers and (for old callers) old header."""
    place.mkdir()
    native = place / "native"
    if previous:
        source = CRATE.relative_to(release.ROOT).as_posix()
        archive = place / "previous.zip"
        release.run(["git", "archive", "--format=zip", "-o", archive, PREVIOUS,
                     f"{source}/include/emuella_j2k.h", f"{source}/tests/native"], cwd=release.ROOT)
        with zipfile.ZipFile(archive) as files:
            files.extractall(place)
        native = place / source / "tests/native"
        shutil.copyfile(place / source / "include/emuella_j2k.h", native / "emuella_j2k.h")
    else:
        shutil.copytree(CRATE / "tests/native", native, ignore=shutil.ignore_patterns("*.rs"))
    # Quoted includes pick the old header beside the old client, or the relocated
    # package header from pkg-config for today's client.
    shutil.copyfile(Path(__file__).with_name("release-consumer.h"), native / "release-consumer.h")
    sources = {}
    for language in ("c", "cc"):
        wrapper = native / f"run.{language}"
        text = (native / f"consumer.{language}").read_text("utf-8")
        entry = "int main(int argc, char **argv) {"
        if text.count(entry) != 1:
            raise release.ReleaseError(f"cannot instrument the {language} consumer")
        instrumented = f'#include "release-consumer.h"\n{entry}\n  if (report_loaded_module()) return 1;'
        wrapper.write_text(text.replace(entry, instrumented), "utf-8")
        sources[language] = wrapper
    return sources


def make(chosen: Path | None) -> None:
    evidence = release.evidence_directory(chosen, "c")
    built = release.build("emuella-j2k-capi")
    headers = list((built / "build").glob("emuella-j2k-capi-*/out/emuella_j2k.h"))
    header = (CRATE / "include/emuella_j2k.h").read_bytes()
    if not headers or any(path.read_bytes() != header for path in headers):
        raise release.ReleaseError("the generated header differs from the package header")
    name = release.folder_name("emuella-j2k-capi")
    version = name.removeprefix("emuella-j2k-capi-").partition("-")[0]
    libraries = {place: (built / library).read_bytes() for place, library in LIBRARIES.items()}
    contents = release.Contents(
        name=name,
        files=release.legal_files("emuella-j2k-capi") | libraries | {
            "include/emuella_j2k.h": header,
            PC: pkg_config_file(version),
        },
        exceptions=frozenset({*libraries, PC, release.RUST_NOTICES}),
    )
    archive = release.package(contents, evidence)
    with release.clean_place() as place:
        folder = release.unpack(archive, contents, place).rename(place / "relocated library")
        release_runtime.inspect(folder / SHARED, evidence, "c")
        check_symbols(folder / SHARED, evidence)
        fixtures = place / "fixtures"
        release.run(["cargo", "run", "--release", "--locked", "-p", "emuella-j2k-capi",
                     "--example", "generate-native-fixture", "--", fixtures], cwd=release.ROOT)
        for previous in (False, True):
            work = place / ("previous" if previous else "current")
            sources = consumers(work, previous)
            (use_on_windows if release.WINDOWS else use_on_linux)(folder, sources, work, fixtures)
    print(f"C library: {archive.name} passed, with C and C++ programs of both libraries")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__))
