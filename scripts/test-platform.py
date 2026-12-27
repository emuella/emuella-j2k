#!/usr/bin/env python3
"""The platform gate must reject empty selections and plausible scalar results."""

from pathlib import Path
import runpy
import unittest

gate = runpy.run_path(str(Path(__file__).with_name("check-platform.py")))


def evidence() -> list[str]:
    lines = []
    for name, components in [("rgb53", 3), ("ht53", 1), ("grey97", 1), ("rate97", 1)]:
        lines += [f"serial {name}", f"limits {name}", "wavelet participants 2", f"parallel {name}"]
        lines += ["wavelet participants 2"] * (2 * components)
        lines.append(f"decode {name}")
        if name == "ht53":
            lines.append("kernel avx2-reconstruct")
        lines.append(f"complete {name}")
    return lines


class PlatformTests(unittest.TestCase):
    def test_exact_success_required(self):
        check = gate["require_test"]
        success = ["test wanted ... ok", "test result: ok. 1 passed; 0 failed; 0 ignored;"]
        check(success, "wanted")
        for lines in [
            ["test result: ok. 0 passed; 0 failed; 0 ignored;"],
            ["test other ... ok", success[1]],
            ["test wanted ... ignored", success[1]],
            success * 2,
        ]:
            with self.assertRaises(ValueError):
                check(lines, "wanted")

    def test_fallback_wrong_backend_and_missing_workers_fail(self):
        check = gate["require_streams"]
        lines = evidence()
        check(lines, "avx2")
        for backend in ["neon", "avx2-bmi2", "scalar"]:
            with self.assertRaises(ValueError):
                check(lines, backend)
        lines.remove("kernel avx2-reconstruct")
        check(lines, "scalar")
        with self.assertRaises(ValueError):
            check(lines, "avx2")
        for index in [lines.index("parallel ht53") + 1, lines.index("parallel rate97") + 2]:
            with self.assertRaises(ValueError):
                check(lines[:index] + lines[index + 1:], "scalar")
        with self.assertRaises(ValueError):
            check(lines[:1] + ["wavelet participants 2"] + lines[1:], "scalar")


if __name__ == "__main__":
    unittest.main()
