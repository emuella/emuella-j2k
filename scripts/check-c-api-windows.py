#!/usr/bin/env python3
"""Build the C library for Windows x86-64 and run its native consumers.

The counterpart of check-c-api.sh for Visual Studio's compiler. The audit of the
source is the same on every system, and stays in that script.
"""

from __future__ import annotations

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
CRATE = ROOT / "crates/emuella-j2k-capi"
MANIFEST = ["--manifest-path", str(CRATE / "Cargo.toml"), "--release", "--locked"]
# What a program needs beside the static library, as
# `cargo rustc --lib --crate-type staticlib -- --print native-static-libs` lists it.
SYSTEM_LIBRARIES = ["kernel32.lib", "ntdll.lib", "userenv.lib", "ws2_32.lib", "dbghelp.lib"]
# The consumers call standard functions that Microsoft has replacements for.
COMMON = ["-nologo", "-W3", "-WX", "-MD", "-D_CRT_SECURE_NO_WARNINGS", f"-I{CRATE / 'include'}"]
LANGUAGES = {
    "c": ["-std:c11", "-experimental:c11atomics"],
    "cc": ["-std:c++17", "-EHsc", "-permissive-"],
}


class CheckError(Exception):
    pass


def run(command: list[object], **options) -> subprocess.CompletedProcess:
    print("+", *command, flush=True)
    result = subprocess.run([str(word) for word in command], check=False, **options)
    if result.returncode:
        raise CheckError(f"{command[0]} ended with status {result.returncode}")
    return result


def compiler_environment() -> dict[str, str]:
    """The environment in which the newest Visual Studio here builds for x86-64."""
    programs = os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")
    vswhere = Path(programs) / "Microsoft Visual Studio/Installer/vswhere.exe"
    found = run([vswhere, "-latest", "-products", "*", "-property", "installationPath",
                 "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"],
                stdout=subprocess.PIPE, text=True).stdout.strip()
    script = Path(found) / "VC/Auxiliary/Build/vcvars64.bat"
    if not found or not script.is_file():
        raise CheckError("Visual Studio with its C++ tools for x86-64 is required")
    listed = subprocess.run(f'"{script}" >nul && set', shell=True, stdout=subprocess.PIPE,
                            text=True, errors="replace", check=False)
    if listed.returncode:
        raise CheckError(f"{script} ended with status {listed.returncode}")
    lines = (line.partition("=") for line in listed.stdout.splitlines())
    return {name.upper(): value for name, _, value in lines if name}


def exported(listing: str) -> list[str]:
    """The names in the table of `dumpbin /exports`: ordinal, hint, address, name."""
    return sorted(re.findall(r"^ +\d+ +[0-9A-F]+ [0-9A-F]{8} (\S+)", listing, re.MULTILINE))


def check(target: Path) -> None:
    environment = compiler_environment()

    def tool(name: str) -> str:
        path = shutil.which(name, path=environment["PATH"])
        if path is None:
            raise CheckError(f"{name} is not among the tools of Visual Studio")
        return path

    building = os.environ | {"CARGO_TARGET_DIR": str(target)}
    run(["cargo", "build", *MANIFEST], env=building)
    release = target / "release"

    headers = list((release / "build").glob("emuella-j2k-capi-*/out/emuella_j2k.h"))
    committed = (CRATE / "include/emuella_j2k.h").read_bytes()
    if not headers or any(header.read_bytes() != committed for header in headers):
        raise CheckError("the generated header differs from include/emuella_j2k.h")

    names = exported(run([tool("dumpbin"), "-nologo", "-exports", release / "emuella_j2k_capi.dll"],
                         env=environment, stdout=subprocess.PIPE, text=True).stdout)
    expected = sorted((CRATE / "exported-symbols.txt").read_text(encoding="utf-8").split())
    if names != expected:
        raise CheckError(f"exported symbols differ: {sorted(set(names) ^ set(expected))}")

    output = target / "emuella-j2k-capi-native"
    output.mkdir(exist_ok=True)
    run(["cargo", "run", *MANIFEST, "--example", "generate-native-fixture", "--", output], env=building)
    # A program finds the shared library beside itself or through PATH.
    running = environment | {"PATH": f"{release}{os.pathsep}{environment['PATH']}"}
    links = {"shared": [release / "emuella_j2k_capi.dll.lib"],
             "static": [release / "emuella_j2k_capi.lib", *SYSTEM_LIBRARIES]}
    for language, options in LANGUAGES.items():
        source = CRATE / f"tests/native/consumer.{language}"
        for link, libraries in links.items():
            program = output / f"consumer-{language}-{link}.exe"
            run([tool("cl"), *COMMON, *options, source, f"-Fe:{program}", f"-Fo:{program}.obj",
                 "-link", *libraries], env=environment, cwd=output)
            run([program, output / "rgb-mct-256x192.j2k", output],
                env=running if link == "shared" else environment)


def main() -> int:
    if sys.platform != "win32":
        print("This check runs on Windows; use scripts/check-c-api.sh elsewhere.", file=sys.stderr)
        return 1
    try:
        if target := os.environ.get("CARGO_TARGET_DIR"):
            check(Path(target).resolve())
        else:
            with tempfile.TemporaryDirectory(prefix="emuella-j2k-capi-") as temporary:
                check(Path(temporary).resolve())
    except (OSError, CheckError) as error:
        print(f"C API check failed: {error}", file=sys.stderr)
        return 1
    print("C API: header, exports and C11 and C++17 consumers of both libraries passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
