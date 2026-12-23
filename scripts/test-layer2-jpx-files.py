#!/usr/bin/env python3
"""Self-contained tests for the JPX-file Layer 2 runner."""

from __future__ import annotations

import argparse
import contextlib
import copy
import importlib.util
import io
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest import mock


sys.dont_write_bytecode = True
SCRIPT = Path(__file__).with_name("run-layer2-jpx-files.py")
SPEC = importlib.util.spec_from_file_location("jpx_file_runner", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
runner = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = runner
SPEC.loader.exec_module(runner)

LOCK = runner.common.Lock("0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64)
PLAN = "jpx_file_comparison"
PAIR = "annex-h/jpx/pair"
NUMBERS = "annex-h/jpx/numbers"


def reference_table(name: str, **changes: object) -> dict[str, object]:
    return {
        "path": f"files/{name}.tif",
        "mapping": "inferred-from-file-number",
        "sample_format": "unsigned-integer",
        "bits_per_sample": 8,
        "extra_channel": "constant-opaque",
        "embedded_icc_profile": True,
    } | changes


def picture_table(reference: object = None, **changes: object) -> dict[str, object]:
    picture = {
        "width": 4,
        "height": 2,
        "components": 3,
        "bits_per_sample": 8,
        "signed": False,
        "pixel_format": "integer",
        "colour_space": "srgb",
    } | changes
    return picture | ({"reference": reference} if reference else {})


def suite_record() -> dict[str, object]:
    def case(name: str, pictures: list[object]) -> dict[str, object]:
        return {
            "id": f"annex-h/jpx/{name}",
            "input": f"files/{name}.jpx",
            "description": f"files/{name}.txt",
            "features": ["multiple-compositing-layers"],
            "pictures": pictures,
        }

    grey = picture_table(width=2, height=1, components=1, colour_space="greyscale")
    numbers = reference_table(
        "numbers",
        mapping="sole-picture",
        sample_format="floating-point",
        bits_per_sample=32,
        extra_channel="none",
        embedded_icc_profile=False,
    )
    half = picture_table(numbers, pixel_format="half-float", bits_per_sample=16, signed=True)
    return {
        PLAN: {
            "pack_id": "pack",
            "standard": "project-authored authority fixture",
            "clauses": ["fixture"],
            "retrieval_commit": "3" * 40,
            "normative_status": "informative",
            "stated_error_bounds": "none",
            "stated_picture_mapping": "none",
            "acceptance": "measured-only",
            "cases": [
                case(
                    "pair",
                    [
                        picture_table(reference_table("pair-0")),
                        picture_table(reference_table("pair-1")),
                        grey,
                    ],
                ),
                case("numbers", [half]),
            ],
            "discrepancies": [
                {"cases": [PAIR], "source": "fixture", "stated": "one", "found": "two"}
            ],
        }
    }


def inventory_record() -> dict[str, object]:
    names = ["pair.jpx", "pair.txt", "pair-0.tif", "pair-1.tif", "spare.tif", "spare.png"]
    names += ["numbers.jpx", "numbers.txt", "numbers.tif"]
    return {"assets": [{"path": f"files/{name}"} for name in names]}


def load(suite: dict[str, object]) -> tuple[runner.JpxCase, ...]:
    return runner.load_jpx_cases(suite, inventory_record(), LOCK)


def line(fields: dict[str, object]) -> str:
    return " ".join(f"{key}={value}" for key, value in fields.items())


def errors_line(picture: int, against: int, channel: int, /, **changes: object) -> str:
    own = picture == against
    return line(
        {
            "errors_of": picture,
            "against": against,
            "channel": channel,
            "samples": 8,
            "peak_error": "2e0" if own else "9e1",
            "mean_squared_error": "7.5e-1" if own else "2.5e3",
        }
        | changes
    )


BROKEN = "departure=MinorVersion clause=M.8 offset=12 leaves_doubt=false"


def pair_lines(case: runner.JpxCase) -> list[str]:
    """What the worker prints of the first case."""
    pictures = [line(runner.picture_record(*one)) for one in enumerate(case.pictures)]
    references = [
        line(runner.reference_record(index, picture, picture.reference))
        for index, picture in enumerate(case.pictures[:2])
    ]
    errors = [
        errors_line(picture, against, channel)
        for picture in range(2)
        for against in range(2)
        for channel in range(3)
    ]
    return [BROKEN, *pictures, *references, *errors]


class PlanTests(unittest.TestCase):
    def test_loads_every_case(self) -> None:
        pair, numbers = load(suite_record())
        self.assertEqual((pair.id, numbers.id), (PAIR, NUMBERS))
        self.assertEqual(pair.pictures[1].reference.path, "files/pair-1.tif")
        self.assertIsNone(pair.pictures[2].reference)
        self.assertEqual(numbers.pictures[0].reference.sample_format, "floating-point")

    def refuses(self, message: str, change) -> None:
        suite = suite_record()
        change(suite[PLAN])
        with self.subTest(message), self.assertRaisesRegex(runner.RunnerError, message):
            load(suite)

    def test_refuses_a_plan_that_is_not_measured_only(self) -> None:
        with self.assertRaisesRegex(runner.RunnerError, "plan is not a table"):
            load({})
        for key, value, message in [
            ("pack_id", "other", "another pack"),
            ("acceptance", "limits", "acceptance is not"),
            ("normative_status", "normative", "normative_status is not"),
            ("stated_error_bounds", "1", "stated_error_bounds is not"),
            ("stated_picture_mapping", "file-number", "stated_picture_mapping is not"),
            ("peak_error_limit", 1, "plan is not a table"),
            ("cases", [], "no cases"),
            ("discrepancies", None, "no list of discrepancies"),
            ("discrepancies", [{}], "discrepancy is not a table"),
        ]:
            self.refuses(message, lambda plan: plan.update({key: value}))
        self.refuses("not of cases", lambda plan: plan["discrepancies"][0].update(cases=["x"]))
        for key in suite_record()[PLAN]:
            self.refuses("plan is not a table", lambda plan: plan.pop(key))

    def test_refuses_cases_outside_the_contract(self) -> None:
        for changes, message in [
            ({"peak_error_limit": 1}, "case is not a table"),
            ({"id": "Has Space"}, "not a plain name"),
            ({"id": NUMBERS}, "repeats a case ID"),
            ({"features": ["other"]}, "list of features"),
            ({"features": [[]]}, "list of features"),
            ({"features": None}, "list of features"),
            ({"pictures": []}, "list of pictures"),
            ({"pictures": [picture_table()] * 17}, "list of pictures"),
            ({"pictures": [None]}, "picture 0 is not a table"),
            ({"input": "files/numbers.jpx"}, "binds a file twice"),
            ({"input": "files/spare.tif"}, "not an inventory-backed .jpx"),
            ({"description": "files/absent.txt"}, "not an inventory-backed .txt"),
        ]:
            self.refuses(message, lambda plan: plan["cases"][0].update(changes))
        for changes, message in [
            ({"peak_error_limit": 1}, "picture 0 is not a table"),
            ({"width": 0}, "width is not an integer"),
            ({"height": True}, "height is not an integer"),
            ({"components": 4}, "components is not an integer"),
            ({"bits_per_sample": 33}, "bits_per_sample is not an integer"),
            ({"signed": 0}, "signed is not a boolean"),
            ({"pixel_format": "mantissa"}, "unknown pixel_format"),
            ({"colour_space": []}, "unknown colour_space"),
        ]:
            self.refuses(message, lambda plan: plan["cases"][0]["pictures"][0].update(changes))
        for changes, message in [
            ({"peak_error_limit": 1}, "reference is not a table"),
            ({"path": "files/spare.png"}, "not an inventory-backed .tif"),
            ({"path": "files/pair-1.tif"}, "binds a file twice"),
            ({"path": "files/numbers.tif"}, "binds a file twice"),
            ({"mapping": "stated"}, "unknown mapping"),
            ({"sample_format": "signed"}, "unknown sample_format"),
            ({"extra_channel": "opacity"}, "unknown extra_channel"),
            ({"embedded_icc_profile": 1}, "embedded_icc_profile is not a boolean"),
            ({"bits_per_sample": 0}, "bits_per_sample is not an integer"),
        ]:
            self.refuses(
                message,
                lambda plan: plan["cases"][0]["pictures"][0]["reference"].update(changes),
            )
        for path in ["../pair.jpx", "/files/pair.jpx"]:
            suite = suite_record()
            suite[PLAN]["cases"][0]["input"] = path
            with self.assertRaisesRegex(runner.common.RunnerError, "safe relative path"):
                load(suite)


class WorkerTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.pair, self.numbers = load(suite_record())

    def measure(
        self, lines: list[str], case: runner.JpxCase | None = None, end: str = "", **options
    ) -> runner.CaseOutcome:
        """The outcome when the worker prints `lines`. It leaves its arguments
        in `arguments`, one to a line."""
        path = self.root / "worker"
        path.write_text(
            f"#!{sys.executable}\n"
            "import pathlib, sys, time\n"
            f"pathlib.Path({str(self.root / 'arguments')!r})"
            ".write_text('\\n'.join(sys.argv[1:]))\n"
            f"for line in {lines!r}:\n    print(line)\n"
            f"{end}\n"
        )
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        timeout = options.pop("timeout", 30.0)
        return runner.measure_case(path, self.root, case or self.pair, timeout, **options)

    def report(self, outcome: runner.CaseOutcome) -> str:
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            runner.print_outcome(outcome)
        return output.getvalue()

    def test_measures_each_picture_and_tests_the_mapping(self) -> None:
        lines = pair_lines(self.pair)
        outcome = self.measure(lines, max_threads=3)
        self.assertEqual((outcome.outcome, outcome.diagnostic), ("measured", ""))
        self.assertEqual(
            (self.root / "arguments").read_text().splitlines(),
            [
                "measure-jpx",
                "--max-threads",
                "3",
                str(self.root / "files/pair.jpx"),
                str(self.root / "files/pair-0.tif"),
                str(self.root / "files/pair-1.tif"),
                "-",
            ],
        )
        report = self.report(outcome)
        self.assertIn("pictures=3 broken_rules=1 outcome=measured\n", report)
        self.assertIn(f"case={PAIR} {BROKEN}\n", report)
        self.assertEqual(report.count("mapping_test=nearest"), 2)
        self.assertEqual(report.count("use=measurement"), 6)
        self.assertEqual(report.count("use=mapping-test"), 6)
        self.assertIn("picture=2 width=2 height=1 components=1", report)
        self.assertIn("reference=none\n", report)
        self.assertIn(
            "picture=0 against=files/pair-0.tif use=measurement channel=0 samples=8 "
            "peak_error=2 mean_squared_error=0.75\n",
            report,
        )
        self.assertNotRegex(report, "pass|limit")

    def test_reports_a_contradicted_mapping_and_exchanges_nothing(self) -> None:
        nearer = {"peak_error": 1, "mean_squared_error": 0.5}
        lines = pair_lines(self.pair)
        lines[-9:-6] = [errors_line(0, 1, channel, **nearer) for channel in range(3)]
        report = self.report(self.measure(lines))
        for number, result in enumerate(["contradicted", "nearest"]):
            self.assertIn(
                f"reference=files/pair-{number}.tif mapping=inferred-from-file-number "
                f"mapping_test={result}",
                report,
            )
        same = {"peak_error": 2, "mean_squared_error": 0.75}
        lines[-9:-6] = [errors_line(0, 1, channel, **same) for channel in range(3)]
        self.assertIn("mapping_test=undecided", self.report(self.measure(lines)))

    def test_measures_numbers(self) -> None:
        picture = self.numbers.pictures[0]
        described = [
            line(runner.picture_record(0, picture)),
            line(runner.reference_record(0, picture, picture.reference)),
        ]
        errors = [
            errors_line(0, 0, channel, peak_error="3.25e2", mean_squared_error="2e4")
            for channel in range(3)
        ]
        outcome = self.measure(described + errors, self.numbers)
        self.assertEqual(outcome.outcome, "measured", outcome.diagnostic)
        self.assertIn("mapping_test=no-other-reference", self.report(outcome))
        self.assertIn("source=codestream-samples", described[0])

    def test_tells_a_refusal_from_a_failure(self) -> None:
        refusal = "refused=unsupported feature=JpxFile"
        fails = "print('emuella-j2k: detail', file=sys.stderr); sys.exit(2)"
        refused = self.measure([BROKEN, refusal], end=fails)
        self.assertEqual((refused.outcome, refused.departures), ("refused", (BROKEN,)))
        self.assertEqual(refused.diagnostic, "JpxFile: emuella-j2k: detail")
        report = self.report(refused)
        self.assertIn(BROKEN, report)
        self.assertNotIn("mapping_test", report)
        for lines, broken in [
            ([], "unknown"),
            ([BROKEN], "1"),
            ([refusal, BROKEN], "unknown"),
            (pair_lines(self.pair), "unknown"),
        ]:
            failed = self.measure(lines, end=fails)
            self.assertIn(f"broken_rules={broken} outcome=failed", self.report(failed))
            self.assertEqual((failed.outcome, failed.errors), ("failed", ()))
            self.assertEqual(failed.diagnostic, "exit 2: emuella-j2k: detail")
        # Neither a refusal nor a record may come with the other.
        for lines, end in [([BROKEN, refusal], ""), (["other", refusal], fails)]:
            self.assertEqual(self.measure(lines, end=end).outcome, "failed")
        failed = self.measure([], end="time.sleep(30)", timeout=0.2)
        self.assertIn("timeout", failed.diagnostic)

    def test_rejects_records_that_are_not_the_measurement(self) -> None:
        good = pair_lines(self.pair)
        changes: list[tuple[str, list[str]]] = [
            ("a channel is missing", good[:-1]),
            ("a channel is repeated", good + good[-1:]),
            ("no picture", good[:1]),
            ("nothing", []),
            ("a broken rule twice", [BROKEN, *good]),
            ("a broken rule at the end", [*good, BROKEN]),
            ("a rule without a clause", ["departure=MinorVersion", *good[1:]]),
        ]
        for key, value in [
            ("errors_of", 0),
            ("against", 0),
            ("channel", 1),
            ("samples", 9),
            ("peak_error", 256),
            ("peak_error", -1),
            ("peak_error", 1.5),
            ("peak_error", "inf"),
            ("mean_squared_error", "nan"),
            # Above the square of the peak, and below the peak's own share.
            ("mean_squared_error", 4.1),
            ("mean_squared_error", 0.4),
            ("passed", "true"),
        ]:
            changed = errors_line(1, 1, 2, **{key: value})
            changes.append((f"{key}={value}", [*good[:-1], changed]))
        for name, lines in changes:
            with self.subTest(name):
                outcome = self.measure(lines)
                self.assertEqual((outcome.outcome, outcome.errors), ("failed", ()))
                self.assertIn("codec worker", outcome.diagnostic)

    def test_rejects_what_is_not_as_the_case_declares(self) -> None:
        good = pair_lines(self.pair)
        for index, old, new, message in [
            (1, "width=4", "width=5", "picture 0 has width 5, but the case declares 4"),
            (2, "codestream=1", "codestream=0", "picture 1 has codestream 0"),
            (2, "signed=false", "signed=true", "picture 1 has signed true"),
            (3, "colour_space=greyscale", "colour_space=srgb", "picture 2 has colour_space"),
            (3, "source=rendered-layer", "source=other", "picture 2 has source other"),
            (4, "extra_channel=constant-opaque", "extra_channel=none", "reference 0 has extra"),
            (5, "embedded_icc_profile=true", "", "reference 1 has embedded_icc_profile None"),
        ]:
            lines = copy.copy(good)
            self.assertIn(old, lines[index])
            lines[index] = lines[index].replace(old, new)
            outcome = self.measure(lines)
            self.assertEqual((outcome.outcome, outcome.errors), ("failed", ()))
            self.assertIn(message, outcome.diagnostic)


class ExecuteTests(unittest.TestCase):
    def test_makes_the_checks_of_the_extended_runner(self) -> None:
        extended = runner.extended
        suite = suite_record()
        contract = (suite, {}, inventory_record(), [], Path("pack"))
        snapshot = extended.common.CodecSnapshot(Path("snapshot"), "4" * 64)
        checked: list[str] = []

        def measure(_codec, _root, case, _timeout, _threads):
            checked.append(case.id)
            return runner.CaseOutcome(case, "refused", "JpxFile: detail")

        output = io.StringIO()
        with (
            mock.patch.multiple(
                extended.common,
                load_lock=lambda _path: LOCK,
                verify_catalogue_checkout=lambda *_: checked.append("catalogue"),
                validate_contract=lambda *_: contract,
                verify_materialisation=lambda *_: (checked.append("pack"), (9, 90))[1],
                inspect_codec_identity=lambda *_: checked.append("identity"),
                snapshot_codec=lambda _: contextlib.nullcontext(snapshot),
                print_codec_identity=lambda *_: None,
                verify_codec_identity_unchanged=lambda *_: checked.append("unchanged"),
            ),
            mock.patch.object(runner, "measure_case", measure),
            contextlib.redirect_stdout(output),
        ):
            arguments = argparse.Namespace(
                lock=Path("lock"),
                testdata=Path("testdata"),
                pack_root=None,
                codec=Path("codec"),
                case=[NUMBERS],
                max_threads=None,
                timeout_seconds=1.0,
            )
            self.assertEqual(extended.execute(arguments, runner.jpx_files()), 0)
        self.assertEqual(checked, ["catalogue", "pack", "identity", NUMBERS, "unchanged"])
        self.assertIn("no result is a pass", output.getvalue())
        self.assertTrue(output.getvalue().endswith("measured=0 refused=1 failed=0\n"))


if __name__ == "__main__":
    unittest.main()
