#!/usr/bin/env python3
"""Self-contained tests for the extended-codestream Layer 2 runner."""

from __future__ import annotations

import argparse
import contextlib
import copy
import dataclasses
import importlib.util
import io
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest import mock


sys.dont_write_bytecode = True
SCRIPT = Path(__file__).with_name("run-layer2-extended-codestreams.py")
SPEC = importlib.util.spec_from_file_location("extended_codestream_runner", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
runner = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = runner
SPEC.loader.exec_module(runner)

LOCK = runner.common.Lock("0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64)
FIRST = "annex-h/extended/first"
SECOND = "annex-h/extended/second"


def case_record(name: str, references: int) -> dict[str, object]:
    return {
        "id": f"annex-h/extended/{name}",
        "coding_extension": "multiple-component-transformation",
        "input": f"files/{name}.j2k",
        "codestream_components": 2,
        "reference_order": "file-number",
        "references": [f"files/{name}-{index}.pgx" for index in range(references)],
        "width": 4,
        "height": 2,
        "bits_per_sample": 8,
        "signed": False,
    }


def suite_record() -> dict[str, object]:
    return {
        "extended_codestream_comparison": {
            "pack_id": "pack",
            "standard": "project-authored authority fixture",
            "clauses": ["fixture"],
            "retrieval_commit": "3" * 40,
            "normative_status": "informative",
            "stated_error_bounds": "none",
            "stated_reference_order": "none",
            "acceptance": "measured-only",
            "cases": [case_record("first", 2), case_record("second", 3)],
        }
    }


def inventory_record(suite: dict[str, object]) -> dict[str, object]:
    cases = suite["extended_codestream_comparison"]["cases"]
    return {
        "assets": [
            {"path": path}
            for case in cases
            for path in [case["input"], *case["references"]]
        ]
        + [{"path": "files/spare.pgx"}, {"path": "files/spare.txt"}]
    }


def record(component: int, **changes: object) -> str:
    fields = {
        "component": component,
        "route": "general-part1",
        "width": 4,
        "height": 2,
        "bits_per_sample": 8,
        "signed": "false",
        "samples": 8,
        "peak_error": 2,
        "mean_squared_error": "0.75000000000000000",
    } | changes
    return " ".join(f"{key}={value}" for key, value in fields.items())


class PlanTests(unittest.TestCase):
    def setUp(self) -> None:
        self.suite = suite_record()
        self.inventory = inventory_record(self.suite)

    def test_loads_every_case_and_selects_by_identity(self) -> None:
        cases = runner.load_extended_cases(self.suite, self.inventory, LOCK)
        self.assertEqual([case.id for case in cases], [FIRST, SECOND])
        self.assertEqual(cases[0].references, ("files/first-0.pgx", "files/first-1.pgx"))
        self.assertEqual(cases[0].reference_order, "file-number")
        self.assertEqual(runner.select_cases(cases, None), cases)
        self.assertEqual(runner.select_cases(cases, [SECOND]), cases[1:])
        self.assertEqual(runner.select_cases(cases, [SECOND, FIRST]), cases)
        with self.assertRaisesRegex(runner.RunnerError, "has no case absent"):
            runner.select_cases(cases, [FIRST, "absent"])

    def test_refuses_a_plan_that_is_not_measured_only(self) -> None:
        plan = "extended_codestream_comparison"
        changes = [
            (lambda suite: suite.pop(plan), "plan is not a table"),
            (lambda suite: suite[plan].update(pack_id="other"), "another pack"),
            (lambda suite: suite[plan].update(acceptance="limits"), "acceptance is not"),
            (
                lambda suite: suite[plan].update(normative_status="normative"),
                "normative_status is not",
            ),
            (
                lambda suite: suite[plan].update(stated_error_bounds="1"),
                "stated_error_bounds is not",
            ),
            (
                lambda suite: suite[plan].update(stated_reference_order="file-number"),
                "stated_reference_order is not",
            ),
            (lambda suite: suite[plan].pop("stated_reference_order"), "plan is not a table"),
            (lambda suite: suite[plan].update(peak_error_limit=1), "plan is not a table"),
            (lambda suite: suite[plan].update(cases=[]), "no cases"),
        ]
        for change, message in changes:
            suite = copy.deepcopy(self.suite)
            change(suite)
            with self.subTest(message), self.assertRaisesRegex(runner.RunnerError, message):
                runner.load_extended_cases(suite, self.inventory, LOCK)

    def test_refuses_cases_outside_the_contract(self) -> None:
        for changes, message in [
            ({"peak_error_limit": 1}, "case is not a table"),
            ({"id": "Has Space"}, "not a plain name"),
            ({"id": SECOND}, "repeats a case ID"),
            ({"coding_extension": "other"}, "unknown coding extension"),
            ({"coding_extension": []}, "unknown coding extension"),
            ({"reference_order": "other"}, "unknown reference order"),
            ({"reference_order": ["file-number"]}, "unknown reference order"),
            ({"codestream_components": 0}, "codestream_components is not an integer"),
            ({"codestream_components": True}, "codestream_components is not an integer"),
            ({"width": 0}, "width is not an integer"),
            ({"height": 2**32}, "height is not an integer"),
            ({"bits_per_sample": 33}, "bits_per_sample is not an integer"),
            ({"bits_per_sample": 8.0}, "bits_per_sample is not an integer"),
            ({"signed": 0}, "signed is not a boolean"),
            ({"references": []}, "list of references"),
            ({"references": ["files/first-0.pgx"] * 2}, "binds a file twice"),
            ({"references": ["files/second-0.pgx"]}, "binds a file twice"),
            ({"references": ["files/absent.pgx"]}, "not an inventory-backed .pgx"),
            ({"references": ["files/spare.txt"]}, "not an inventory-backed .pgx"),
            ({"input": "files/spare.pgx"}, "not an inventory-backed .j2k"),
        ]:
            suite = copy.deepcopy(self.suite)
            suite["extended_codestream_comparison"]["cases"][0].update(changes)
            with self.subTest(changes), self.assertRaisesRegex(runner.RunnerError, message):
                runner.load_extended_cases(suite, self.inventory, LOCK)
        for field in case_record("first", 2):
            suite = copy.deepcopy(self.suite)
            del suite["extended_codestream_comparison"]["cases"][0][field]
            with self.subTest(field), self.assertRaisesRegex(
                runner.RunnerError, "case is not a table"
            ):
                runner.load_extended_cases(suite, self.inventory, LOCK)
        for path in ["../first.j2k", "/files/first.j2k"]:
            suite = copy.deepcopy(self.suite)
            suite["extended_codestream_comparison"]["cases"][0]["input"] = path
            with self.assertRaisesRegex(runner.common.RunnerError, "safe relative path"):
                runner.load_extended_cases(suite, self.inventory, LOCK)


class WorkerTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        suite = suite_record()
        self.cases = runner.load_extended_cases(suite, inventory_record(suite), LOCK)

    def worker(self, body: str) -> Path:
        """A worker whose arguments are left in `arguments`, one to a line."""
        path = self.root / "worker"
        path.write_text(
            f"#!{sys.executable}\n"
            "import pathlib, sys, time\n"
            f"pathlib.Path({str(self.root / 'arguments')!r})"
            ".write_text('\\n'.join(sys.argv[1:]))\n"
            f"{body}\n"
        )
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return path

    def measure(self, body: str, **options: object) -> runner.CaseOutcome:
        return runner.measure_case(
            self.worker(body), self.root, self.cases[0], options.pop("timeout", 30.0), **options
        )

    def test_measures_a_case_in_one_decode(self) -> None:
        lines = [record(0), record(1, peak_error=0, mean_squared_error="0.0")]
        outcome = self.measure(f"print({chr(10).join(lines)!r})", max_threads=3)
        self.assertEqual(outcome.outcome, "measured")
        self.assertEqual(
            [(errors.peak_error, errors.mean_squared_error) for errors in outcome.components],
            [(2, 0.75), (0, 0.0)],
        )
        self.assertEqual(
            (self.root / "arguments").read_text().splitlines(),
            [
                "measure-pgx",
                "--max-threads",
                "3",
                str(self.root / "files/first.j2k"),
                str(self.root / "files/first-0.pgx"),
                str(self.root / "files/first-1.pgx"),
            ],
        )
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            runner.print_outcome(outcome)
        report = output.getvalue()
        self.assertIn(
            "output_components=2 reference_order=file-number outcome=measured", report
        )
        self.assertIn(
            "component=0 reference=files/first-0.pgx route=general-part1", report
        )
        self.assertIn("peak_error=2 mean_squared_error=0.75\n", report)
        self.assertNotRegex(report, "pass|limit")

    def test_tells_a_refusal_from_a_failure(self) -> None:
        refusal = "print('refused=unsupported feature=CodingStyle')\n"
        refused = self.measure(
            refusal + "print('emuella-j2k: detail', file=sys.stderr); sys.exit(2)"
        )
        self.assertEqual(refused.outcome, "refused")
        self.assertEqual(refused.diagnostic, "CodingStyle: emuella-j2k: detail")
        failed = self.measure(
            f"print('cannot read {self.root}/files/first.j2k', file=sys.stderr); sys.exit(2)"
        )
        self.assertEqual(failed.outcome, "failed")
        self.assertEqual(failed.diagnostic, "exit 2: cannot read files/first.j2k")
        # Records before a failing exit are no measurement.
        failed = self.measure(f"print({record(0)!r}); print({record(1)!r}); sys.exit(2)")
        self.assertEqual((failed.outcome, failed.components), ("failed", ()))
        failed = self.measure("import os, signal; os.kill(os.getpid(), signal.SIGKILL)")
        self.assertTrue(failed.diagnostic.startswith("signal 9"))
        failed = self.measure("time.sleep(30)", timeout=0.2)
        self.assertIn("timeout", failed.diagnostic)

    def test_rejects_records_that_are_not_the_measurement(self) -> None:
        for lines in [
            [],
            [record(0)],
            [record(0), record(1), record(2)],
            [record(1), record(0)],
            [record(0), record(1) + " passed=true"],
            [record(0), record(1) + " route=other"],
            [record(0), record(1, samples=9)],
            [record(0), record(1, width=0, samples=0)],
            [record(0), record(1, signed="no")],
            [record(0), record(1, peak_error=256, mean_squared_error="9000.0")],
            [record(0), record(1, peak_error=-1)],
            [record(0), record(1, bits_per_sample=-1)],
            [record(0), record(1, bits_per_sample=0, peak_error=0, mean_squared_error=0)],
            [record(0), record(1, bits_per_sample=33)],
            [record(0), record(1, bits_per_sample=10**12)],
            [record(0), record(1, mean_squared_error="nan")],
            # Above the square of the peak, and below the peak's own share.
            [record(0), record(1, mean_squared_error="4.1")],
            [record(0), record(1, mean_squared_error="0.4")],
        ]:
            with self.subTest(lines):
                outcome = self.measure(
                    f"print({chr(10).join(lines)!r}) if {bool(lines)} else None"
                )
                self.assertEqual((outcome.outcome, outcome.components), ("failed", ()))
                self.assertIn("codec worker", outcome.diagnostic)

    def test_rejects_components_other_than_the_case_declares(self) -> None:
        for field, changes in {
            "width": {"width": 8, "height": 1},
            "height": {"height": 3, "samples": 12},
            "bits_per_sample": {"bits_per_sample": 9},
            "signed": {"signed": "true"},
        }.items():
            lines = [record(0), record(1, **changes)]
            outcome = self.measure(f"print({chr(10).join(lines)!r})")
            self.assertEqual((outcome.outcome, outcome.components), ("failed", ()))
            self.assertIn(f"component 1 has {field} ", outcome.diagnostic)

    def test_accepts_one_small_error_among_many_samples(self) -> None:
        case = dataclasses.replace(
            self.cases[0], width=1_000_003, height=300, references=("files/first-0.pgx",)
        )
        samples = case.width * case.height
        line = record(
            0,
            width=case.width,
            height=case.height,
            samples=samples,
            peak_error=1,
            mean_squared_error=1 / samples,
        )
        outcome = runner.measure_case(self.worker(f"print({line!r})"), self.root, case, 30.0)
        self.assertEqual(outcome.outcome, "measured")


class ExecuteTests(unittest.TestCase):
    def execute(self, outcomes: dict[str, str]) -> tuple[int, list[str], str]:
        suite = suite_record()
        events: list[str] = []
        snapshot = runner.common.CodecSnapshot(Path("snapshot"), "4" * 64)

        @contextlib.contextmanager
        def snapshot_codec(_identity: object):
            events.append("snapshot")
            yield snapshot

        def measure(codec, _root, case, _timeout, _threads):
            self.assertEqual(codec, snapshot.path)
            events.append(case.id)
            return runner.CaseOutcome(case, outcomes[case.id])

        def logged(name: str, value: object = None):
            return lambda *_: (events.append(name), value)[1]

        output = io.StringIO()
        with (
            mock.patch.multiple(
                runner.common,
                load_lock=lambda _path: LOCK,
                verify_catalogue_checkout=logged("catalogue"),
                validate_contract=logged(
                    "contract", (suite, {}, inventory_record(suite), [], Path("pack"))
                ),
                verify_materialisation=logged("materialisation", (9, 90)),
                inspect_codec_identity=logged("identity"),
                snapshot_codec=snapshot_codec,
                print_codec_identity=logged("print"),
                verify_codec_identity_unchanged=logged("unchanged"),
            ),
            mock.patch.object(runner, "measure_case", measure),
            contextlib.redirect_stdout(output),
        ):
            status = runner.execute(
                argparse.Namespace(
                    lock=Path("lock"),
                    testdata=Path("testdata"),
                    pack_root=None,
                    codec=Path("codec"),
                    case=list(outcomes),
                    max_threads=None,
                    timeout_seconds=1.0,
                )
            )
        return status, events, output.getvalue()

    def test_verifies_everything_before_the_codec_runs(self) -> None:
        status, events, output = self.execute({FIRST: "measured", SECOND: "refused"})
        self.assertEqual(status, 0)
        self.assertEqual(
            events,
            [
                "catalogue",
                "contract",
                "materialisation",
                "identity",
                "snapshot",
                "print",
                FIRST,
                SECOND,
                "unchanged",
            ],
        )
        self.assertTrue(output.endswith("measured=1 refused=1 failed=0\n"))
        self.assertIn("no result is a pass", output)
        self.assertIn("states no reference order", output)

    def test_a_failure_fails_the_run(self) -> None:
        self.assertEqual(self.execute({SECOND: "failed"})[0], 1)


if __name__ == "__main__":
    unittest.main()
