"""Find Visual Studio's compiler, and how the native consumers are compiled with it."""

from __future__ import annotations

import os
import subprocess
from pathlib import Path

# The consumers call standard functions that Microsoft has replacements for.
COMMON = ["-nologo", "-W3", "-WX", "-MD", "-D_CRT_SECURE_NO_WARNINGS"]
LANGUAGES = {
    "c": ["-std:c11", "-experimental:c11atomics"],
    "cc": ["-std:c++17", "-EHsc", "-permissive-"],
}


def environment(base: dict[str, str]) -> dict[str, str]:
    """The environment in which the newest Visual Studio here builds for x86-64."""
    programs = os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")
    vswhere = Path(programs) / "Microsoft Visual Studio/Installer/vswhere.exe"
    found = subprocess.run(
        [vswhere, "-latest", "-products", "*", "-property", "installationPath",
         "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64"],
        stdout=subprocess.PIPE, text=True, check=False,
    ).stdout.strip()
    script = Path(found) / "VC/Auxiliary/Build/vcvars64.bat"
    if not found or not script.is_file():
        raise OSError("Visual Studio with its C++ tools for x86-64 is required")
    listed = subprocess.run(f'"{script}" >nul && set', shell=True, stdout=subprocess.PIPE,
                            text=True, errors="replace", check=False, env=base)
    if listed.returncode:
        raise OSError(f"{script} ended with status {listed.returncode}")
    lines = (line.partition("=") for line in listed.stdout.splitlines())
    return {name.upper(): value for name, _, value in lines if name}
