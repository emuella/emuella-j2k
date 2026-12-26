"""Verified local runs for optional, synthetic interoperability probes."""

from __future__ import annotations

from collections.abc import Sequence
from contextlib import ExitStack
import hashlib
import importlib.util
import json
import math
import operator
import os
from pathlib import Path
import platform
import re
import subprocess
import sys


SPEC = importlib.util.spec_from_file_location(
    "layer2_inspection", Path(__file__).with_name("run-layer2-conformance-inspection.py")
)
assert SPEC is not None and SPEC.loader is not None
layer2 = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = layer2
SPEC.loader.exec_module(layer2)


class ProbeError(Exception):
    """An identity, invocation or comparison precondition failed."""


def compare(expected: Sequence[int], actual: Sequence[int]) -> dict[str, int | float]:
    """Measure a complete, aligned integer sequence without applying a threshold."""
    samples = len(expected)
    if not samples or len(actual) != samples:
        raise ProbeError(
            f"expected {samples} samples, received {len(actual)} (need equal non-zero counts)"
        )
    peak = mismatches = squared = 0
    for left, right in zip(expected, actual, strict=True):
        error = abs(operator.index(left) - operator.index(right))
        peak = max(peak, error)
        mismatches += error != 0
        squared += error * error
    return dict(peak=peak, mse=squared / samples, mismatches=mismatches, samples=samples)


def _libraries(output: str) -> dict[str, dict]:
    """Read glibc ldd paths. The kernel's virtual object has no backing file."""
    libraries = {}
    for line in output.splitlines():
        line = line.strip()
        if re.fullmatch(r"linux-vdso\.so\.1 \(0x[\da-f]+\)", line):
            continue
        match = re.fullmatch(r"(?:(\S+) => )?(/.+) \(0x[\da-f]+\)", line)
        if not match:
            raise ProbeError("unresolved or unrecognised ldd dependency")
        name, path = match.groups()
        libraries[name or path] = {"path": path, "sha256": layer2.sha256_file(Path(path))}
    if not libraries:
        raise ProbeError("no shared libraries identified")
    return libraries


class Probe:
    """Bind a fresh private report to the current checkout and trusted tools."""

    def __init__(
        self, output: Path, tools: dict[str, Path], *, pins: dict[str, str] | None = None
    ):
        self.root = output.absolute()
        self._tools = dict(tools)
        self._pins = dict(pins or {})
        self._digests: dict[Path, str] = {}
        self._stack = ExitStack()
        self._active = False
        self._report = {
            "complete": False,
            "system": platform.system(),
            "release": platform.release(),
            "machine": platform.machine(),
            "python": platform.python_version(),
            "invocations": [],
            "rows": [],
        }

    def _tool_digest(self, path: Path) -> str:
        try:
            digest = layer2.sha256_file(path)
        except layer2.RunnerError as error:
            raise ProbeError(f"cannot identify executable {path}") from error
        if self._digests.setdefault(path, digest) != digest:
            raise ProbeError(f"executable changed: {path}")
        return digest

    def _identities(self) -> dict[str, dict]:
        identities = {}
        for name, path in self._tools.items():
            if not path.is_absolute() or not path.is_file() or not os.access(path, os.X_OK):
                raise ProbeError(f"{name} needs an absolute executable path")
            digest = self._tool_digest(path)
            if name in self._pins and digest != self._pins[name]:
                raise ProbeError(f"{name} executable does not match its SHA-256 pin")
            # ldd can run the selected program. Only opt in trusted local tools.
            result = subprocess.run(
                ["/usr/bin/ldd", path], cwd=self.root, env=self._env,
                capture_output=True, text=True, timeout=10,
            )
            if result.returncode or result.stderr:
                raise ProbeError(f"cannot identify shared libraries for {name}")
            identities[name] = {
                "path": str(path), "sha256": digest, "libraries": _libraries(result.stdout),
            }
        return identities

    def __enter__(self) -> Probe:
        if self.root.resolve().is_relative_to(layer2.ROOT):
            raise ProbeError("probe output must be outside the checkout")
        if self._pins.keys() - self._tools.keys():
            raise ProbeError("pin for undeclared tool")
        try:
            self.root.mkdir(mode=0o700)
            self.root = self.root.resolve()
            self._env = {"LC_ALL": "C", "PATH": "/usr/bin:/bin", "TMPDIR": str(self.root)}
            self._report["environment"] = self._env
            self._report["tools"] = self._identities()
            self._identity = layer2.inspect_codec_identity(layer2.canonical_codec_path(), False)
            build = self._identity.verified_build
            if build is None:
                raise ProbeError("a verified Layer 2 build is required")
            snapshot = self._stack.enter_context(layer2.snapshot_codec(self._identity))
            self.codec = snapshot.path
            self._report["codec"] = {
                "recipe": build.recipe, "path": str(build.path), "sha256": build.sha256,
                "snapshot_sha256": snapshot.sha256,
            }
        except (OSError, subprocess.SubprocessError, layer2.RunnerError) as error:
            self._stack.close()
            raise ProbeError(f"cannot prepare probe: {error}") from error
        self._active = True
        return self

    def __exit__(self, exc_type, exc, traceback) -> None:
        self._active = False
        try:
            with self._stack:
                layer2.verify_codec_identity_unchanged(self._identity)
                if self._identities() != self._report["tools"]:
                    raise ProbeError("external executable or shared library changed")
            self._report["complete"] = exc_type is None
        except (OSError, subprocess.SubprocessError, layer2.RunnerError) as error:
            raise ProbeError(f"cannot verify completed probe: {error}") from error
        finally:
            with (self.root / "report.json").open("x", encoding="utf-8") as stream:
                json.dump(self._report, stream, indent=2, sort_keys=True, allow_nan=False)
                stream.write("\n")

    def record(self, **fields) -> None:
        """Preserve a caller-authored row as it was at observation time."""
        if not self._active:
            raise ProbeError("probe is not active")
        self._report["rows"].append(json.loads(json.dumps(fields, allow_nan=False)))

    def run(
        self, argv: list[str | Path], cwd: Path, timeout: float = 10
    ) -> subprocess.CompletedProcess[bytes]:
        """Return captured bytes to the caller and retain only invocation metadata."""
        if not self._active:
            raise ProbeError("probe is not active")
        if not argv or Path(argv[0]) not in (self.codec, *self._digests):
            raise ProbeError("undeclared executable")
        if Path(argv[0]) != self.codec:
            self._tool_digest(Path(argv[0]))
        if not math.isfinite(timeout) or timeout <= 0:
            raise ProbeError("timeout must be finite and positive")
        cwd = cwd.resolve()
        if not cwd.is_relative_to(self.root):
            raise ProbeError("working directory must be within the probe output")
        command = [str(arg) for arg in argv]
        invocation = {"argv": command, "cwd": str(cwd), "timeout": timeout, "returncode": None}
        self._report["invocations"].append(invocation)
        try:
            result = subprocess.run(
                command, cwd=cwd, env=self._env, stdin=subprocess.DEVNULL,
                capture_output=True, timeout=timeout,
            )
        except subprocess.TimeoutExpired:
            invocation["timed_out"] = True
            raise
        except OSError as error:
            invocation["errno"] = error.errno
            raise
        invocation["returncode"] = result.returncode
        for key, data in (("stdout", result.stdout), ("stderr", result.stderr)):
            invocation[key] = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
        return result
