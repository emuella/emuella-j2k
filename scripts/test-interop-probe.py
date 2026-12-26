#!/usr/bin/env python3
"""Exercise probe controls without installed peers, ldd, Cargo or a Git checkout."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

sys.dont_write_bytecode = True

from interop_probe import Probe, ProbeError, compare, layer2


class ComparisonTests(unittest.TestCase):
    def test_all_samples_and_signed_differences(self):
        self.assertEqual(
            compare([-1, 7, 3], [-1, 4, 4]),
            {"peak": 3, "mse": 10 / 3, "mismatches": 2, "samples": 3},
        )
        self.assertEqual(compare(b"abc", b"abc")["mismatches"], 0)
        self.assertEqual(compare([0], [2**32 - 1])["peak"], 2**32 - 1)

    def test_empty_truncated_and_extra_output(self):
        for expected, actual in (([], []), ([1, 2], [1]), ([1], [1, 2])):
            with self.subTest(actual=actual), self.assertRaises(ProbeError):
                compare(expected, actual)


class ProbeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name).resolve()
        self.output = root / "probe"
        self.cached = root / "cached"
        self.cached.write_bytes(b"test executable")
        self.build = SimpleNamespace(
            path=self.cached,
            sha256=layer2.sha256_file(self.cached),
            codec=SimpleNamespace(root=root, commit="revision"),
            recipe={"codec": "revision", "tree": "tree"},
            verify_sources=mock.Mock(),
        )
        self.prepare = self.enterContext(
            mock.patch.object(layer2.build, "prepare", return_value=self.build)
        )
        self.library = root / "stand-in library"
        self.library.write_bytes(b"library")
        self.tool = Path(sys.executable)
        self.tools = {"reader": self.tool}
        self.ldd = mock.Mock(return_value=(
            "linux-vdso.so.1 (0xaaaa)\n"
            f"libreader.so => {self.library} (0xbbbb)\n"
            f"{self.library} (0xcccc)\n"
        ))
        run = subprocess.run

        def stand_in(argv, **options):
            if argv[0] == "/usr/bin/ldd":
                return subprocess.CompletedProcess(argv, 0, self.ldd(), "")
            return run(argv, **options)

        self.enterContext(mock.patch.object(subprocess, "run", side_effect=stand_in))

    def report(self):
        return json.loads((self.output / "report.json").read_text(encoding="utf-8"))

    def test_private_snapshot_and_invocations(self):
        pins = {"reader": layer2.sha256_file(self.tool)}
        with Probe(self.output, self.tools, pins=pins) as probe:
            self.assertNotEqual(probe.codec, self.cached)
            self.assertEqual(layer2.sha256_file(probe.codec), self.build.sha256)
            result = probe.run([self.tool, "-c", "print(1234)"], probe.root)
            self.assertEqual(result.stdout.strip(), b"1234")
            refused = probe.run([self.tool, "-c", "import sys; sys.exit(2)"], probe.root)
            self.assertEqual(refused.returncode, 2)
            with self.assertRaises(subprocess.TimeoutExpired):
                probe.run([self.tool, "-c", "import time; time.sleep(30)"], probe.root, 0.1)
        self.assertFalse(probe.codec.exists())
        self.prepare.assert_called_once()
        self.build.verify_sources.assert_called_once()
        self.assertEqual(self.ldd.call_count, 2)
        report = self.report()
        self.assertTrue(report["complete"])
        self.assertEqual(report["codec"]["recipe"], self.build.recipe)
        self.assertEqual(report["codec"]["snapshot_sha256"], self.build.sha256)
        self.assertEqual(report["tools"]["reader"]["sha256"], pins["reader"])
        libraries = report["tools"]["reader"]["libraries"]
        self.assertEqual(libraries["libreader.so"]["sha256"], layer2.sha256_file(self.library))
        ok, refused, timeout = report["invocations"]
        self.assertEqual(ok["returncode"], 0)
        self.assertEqual(ok["stdout"]["sha256"], hashlib.sha256(result.stdout).hexdigest())
        self.assertEqual(refused["returncode"], 2)
        self.assertTrue(timeout["timed_out"])
        self.assertIsNone(timeout["returncode"])
        self.assertEqual(report["rows"], [])

    def test_no_verdict_from_sample_equality_or_exit_status(self):
        with Probe(self.output, self.tools) as probe:
            # The reader ignored the requested operation and returned its input.
            copied = probe.run([self.tool, "-c", "print(1234)"], probe.root)
            probe.record(operation="ignored", comparison=compare(b"1234", copied.stdout.strip()))
            probe.record(operation="unsupported")
            probe.record(operation="inconclusive")
        self.assertEqual(self.report()["rows"], [
            {"operation": "ignored", "comparison": compare(b"1234", b"1234")},
            {"operation": "unsupported"},
            {"operation": "inconclusive"},
        ])

    def test_wrong_or_unknown_pin_stops_before_ldd(self):
        for name in ("reader", "other"):
            with self.subTest(name=name), self.assertRaisesRegex(ProbeError, "pin"):
                with Probe(self.output.parent / name, self.tools, pins={name: "0" * 64}):
                    self.fail("entered with invalid pin")
        self.ldd.assert_not_called()
        self.prepare.assert_not_called()

    def test_missing_dependencies_and_relative_executables(self):
        self.ldd.return_value = "libreader.so => not found\n"
        for name, tool in (("relative", Path("python3")), ("missing", self.tool)):
            with self.subTest(name=name), self.assertRaises(ProbeError):
                with Probe(self.output.parent / name, {"reader": tool}):
                    self.fail("unverified tool")

    def test_refuse_reuse_or_undeclared_commands(self):
        with Probe(self.output, {}) as probe:
            with self.assertRaisesRegex(ProbeError, "undeclared"):
                probe.run([self.tool], probe.root)
            with self.assertRaisesRegex(ProbeError, "working directory"):
                probe.run([probe.codec], probe.root.parent)
        with self.assertRaises(ProbeError):
            with Probe(self.output, {}):
                self.fail("reused output")
        self.assertEqual(self.report()["invocations"], [])

    def test_changed_shared_library_invalidates_rows(self):
        with self.assertRaisesRegex(ProbeError, "shared library"):
            with Probe(self.output, self.tools) as probe:
                probe.record(operation="example")
                self.library.write_bytes(b"changed")
        self.assertFalse(self.report()["complete"])

    def test_changed_external_executable_is_never_invoked(self):
        self.library.chmod(0o700)
        with self.assertRaisesRegex(ProbeError, "executable changed"):
            with Probe(self.output, {"peer": self.library}) as probe:
                self.library.write_bytes(b"changed")
                with self.assertRaisesRegex(ProbeError, "executable changed"):
                    probe.run([self.library], probe.root)
        self.assertEqual(self.ldd.call_count, 1)
        self.assertFalse(self.report()["complete"])

    def test_modified_snapshot_or_build_invalidates_report(self):
        for name in ("snapshot", "cache"):
            path = self.output.parent / name
            with self.subTest(name=name), self.assertRaisesRegex(ProbeError, "changed"):
                with Probe(path, {}) as probe:
                    changed = probe.codec if name == "snapshot" else self.cached
                    changed.chmod(0o700)
                    changed.write_bytes(b"changed")
            self.assertFalse(json.loads((path / "report.json").read_text())["complete"])

    def test_caller_failure_preserves_incomplete_evidence(self):
        with self.assertRaisesRegex(ValueError, "truncated"):
            with Probe(self.output, {}) as probe:
                probe.record(case=1)
                raise ValueError("truncated")
        report = self.report()
        self.assertFalse(report["complete"])
        self.assertEqual(report["rows"], [{"case": 1}])
        self.build.verify_sources.assert_called_once()


if __name__ == "__main__":
    unittest.main()
