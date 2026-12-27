"""Measure the direct runtime dependencies of the exact installed binaries."""

from __future__ import annotations

import json
import re
import shutil
from pathlib import Path

import release_bundle as release
import windows_compiler


def dumpbin(binary: Path, operation: str) -> str:
    env = windows_compiler.environment(release.clean_environment())
    tool = shutil.which("dumpbin", path=env["PATH"])
    if not tool:
        raise release.ReleaseError("Visual Studio dumpbin is required")
    return release.answer([tool, "-nologo", operation, binary], env=env)


def inspect(binary: Path, evidence: Path, label: str) -> dict:
    """Record PE imports or ELF DT_NEEDED and symbol version requirements."""
    data = {"file": binary.name, "sha256": release.sha256_bytes(binary.read_bytes())}
    if release.WINDOWS:
        imports = dumpbin(binary, "-dependents")
        libraries = sorted(re.findall(r"^ +([\w.-]+\.dll)\s*$", imports, re.I | re.M))
        if binary.suffix == ".pyd" and (
            [lib.lower() for lib in libraries if lib.lower().startswith("python")] != ["python3.dll"]
        ):
            raise release.ReleaseError(f"expected only the stable Python DLL, got {libraries}")
    else:
        imports = release.answer(["readelf", "--wide", "--dynamic", "--version-info", binary],
                                 env=release.clean_environment() | {"LC_ALL": "C"})
        libraries = sorted(re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", imports))
        versions = sorted({tuple(map(int, v.split(".")))
                           for v in re.findall(r"Name: GLIBC_([\d.]+)", imports)})
        if not versions:
            raise release.ReleaseError(f"missing glibc symbol versions for {binary.name}")
        data["glibc"] = [".".join(map(str, version)) for version in versions]
    if not libraries:
        raise release.ReleaseError(f"no runtime dependencies found for {binary.name}")
    data["libraries"] = libraries
    print("Runtime", data)
    (evidence / f"{label}-runtime.json").write_text(json.dumps(data, indent=2) + "\n", "utf-8")
    return data
