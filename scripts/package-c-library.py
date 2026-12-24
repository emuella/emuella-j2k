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
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
import windows_compiler  # noqa: E402

CRATE = release.ROOT / "crates/emuella-j2k-capi"
PC = "lib/pkgconfig/emuella-j2k-capi.pc"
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
    """Read our own `pkg-config` file where there is no `pkg-config`."""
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
        return flag[:2] + os.path.normpath(flag[2:]) if flag[:2] in ("-I", "-L") else flag
    return [normal(flag) for flag in first] == [normal(flag) for flag in second]


def flags(folder: Path, environment: dict[str, str]) -> dict[str, list[str]]:
    """The options for the unpacked archive, from `pkg-config` where there is one."""
    ours = expand(folder / PC)
    if release.WINDOWS:
        # The image has no pkg-config for this compiler; `expand` is checked
        # against the real one on Linux.
        return ours
    program = shutil.which("pkg-config")
    if program is None:
        raise release.ReleaseError("pkg-config is needed to use the C library from its archive")
    environment = environment | {"PKG_CONFIG_LIBDIR": str((folder / PC).parent)}

    def ask(*options: str) -> list[str]:
        return shlex.split(release.answer([program, *options, Path(PC).stem], env=environment))

    theirs = {"Cflags": ask("--cflags"), "Libs": ask("--libs")}
    static = ask("--static", "--libs")
    if not (
        same_flags(ours["Cflags"], theirs["Cflags"])
        and same_flags(ours["Libs"], theirs["Libs"])
        and same_flags(ours["Libs"] + ours["Libs.private"], static)
    ):
        raise release.ReleaseError(f"pkg-config reads {PC} differently: {theirs}, {static}")
    return theirs | {"Libs.private": static[len(theirs["Libs"]):]}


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
            release.run([program, fixtures / "rgb-mct-256x192.j2k", fixtures], cwd=place,
                        env=running if link == "shared" else environment)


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
            release.run([program, fixtures / "rgb-mct-256x192.j2k", fixtures], cwd=place,
                        env=running if link == "shared" else environment)


def make(chosen: Path | None) -> None:
    evidence = release.evidence_directory(chosen, "c")
    built = release.build("emuella-j2k-capi")
    name = release.folder_name("emuella-j2k-capi")
    version = name.removeprefix("emuella-j2k-capi-").partition("-")[0]
    libraries = {place: (built / library).read_bytes() for place, library in LIBRARIES.items()}
    contents = release.Contents(
        name=name,
        files=release.legal_files("emuella-j2k-capi") | libraries | {
            "include/emuella_j2k.h": (CRATE / "include/emuella_j2k.h").read_bytes(),
            PC: pkg_config_file(version),
        },
        exceptions=frozenset({*libraries, PC, release.RUST_NOTICES}),
    )
    archive = release.package(contents, evidence)
    with release.clean_place() as place:
        folder = release.unpack(archive, contents, place)
        # The sources are copied, so that they find the header of the archive alone.
        native = shutil.copytree(CRATE / "tests/native", place / "consumers",
                                 ignore=shutil.ignore_patterns("*.rs"))
        sources = {language: native / f"consumer.{language}" for language in ("c", "cc")}
        fixtures = place / "fixtures"
        release.run(["cargo", "run", "--release", "--locked", "-p", "emuella-j2k-capi",
                     "--example", "generate-native-fixture", "--", fixtures], cwd=release.ROOT)
        (use_on_windows if release.WINDOWS else use_on_linux)(folder, sources, place, fixtures)
    print(f"C library: {archive.name} passed, with C and C++ programs of both libraries")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__))
