#!/usr/bin/env python3
"""Self-contained tests for the decoded-pixel Layer 2 runner."""

from __future__ import annotations

import contextlib
import copy
import importlib.util
import io
import re
from pathlib import Path
import sys
import tempfile
import textwrap
import unittest
from unittest import mock


sys.dont_write_bytecode = True
SCRIPT = Path(__file__).with_name("run-layer2-decoded-pixel-canary.py")
SPEC = importlib.util.spec_from_file_location("decoded_pixel_runner", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
runner = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = runner
SPEC.loader.exec_module(runner)


def comparison_case() -> runner.ComparisonCase:
    return runner.ComparisonCase(
        id=runner.DEFAULT_CASE,
        input="files/input.j2k",
        reference="files/reference.pgx",
        component=0,
        output_window=False,
        resolution_reduction=0,
        output_origin_x=0,
        output_origin_y=0,
        width=2,
        height=2,
        bits_per_sample=8,
        signed=False,
        peak_error_limit=0,
        mean_squared_error_limit=0.0,
    )


class ContractTests(unittest.TestCase):
    def setUp(self) -> None:
        self.lock = runner.common.Lock(
            "0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64
        )
        self.inventory = {
            "assets": [
                {"path": "files/input.j2k"},
                {"path": "files/reference.pgx"},
                {"path": "files/reduced-reference.pgx"},
                {"path": "files/component-2.pgx"},
            ]
        }
        self.suite = {
            "decoded_pixel_comparison": {
                "pack_id": "pack",
                "standard": "project-authored authority fixture",
                "clauses": ["fixture"],
                "retrieval_commit": "3" * 40,
                "cases": [
                    {
                        "id": runner.DEFAULT_CASE,
                        "compliance_class": "0",
                        "profile": 0,
                        "decoder": "J2K",
                        "input": "files/input.j2k",
                        "reference": "files/reference.pgx",
                        "component": 0,
                        "resolution_reduction": 0,
                        "width": 2,
                        "height": 2,
                        "bits_per_sample": 8,
                        "signed": False,
                        "peak_error_limit": 0,
                        "mean_squared_error_limit": 0.0,
                    },
                    {
                        "id": "project-authored/class1/component-2",
                        "compliance_class": "1",
                        "profile": 0,
                        "decoder": "J2K",
                        "input": "files/input.j2k",
                        "reference": "files/component-2.pgx",
                        "component": 2,
                        "resolution_reduction": 0,
                        "width": 2,
                        "height": 2,
                        "bits_per_sample": 8,
                        "signed": False,
                        "peak_error_limit": 1,
                        "mean_squared_error_limit": 0.5,
                    },
                ],
                "choice_groups": [
                    {
                        "id": "project-authored/choice",
                        "compliance_class": "0",
                        "profile": 0,
                        "decoder": "J2K",
                        "input": "files/input.j2k",
                        "minimum_passing_alternatives": 1,
                        "alternatives": [
                            {
                                "id": "window",
                                "reference": "files/reference.pgx",
                                "component": 0,
                                "resolution_reduction": 0,
                                "output_origin_x": 1,
                                "output_origin_y": 2,
                                "width": 2,
                                "height": 2,
                                "bits_per_sample": 8,
                                "signed": False,
                                "peak_error_limit": 0,
                                "mean_squared_error_limit": 0.0,
                            },
                            {
                                "id": "reduced",
                                "reference": "files/reduced-reference.pgx",
                                "component": 0,
                                "resolution_reduction": 1,
                                "output_origin_x": 0,
                                "output_origin_y": 0,
                                "width": 2,
                                "height": 2,
                                "bits_per_sample": 8,
                                "signed": False,
                                "peak_error_limit": 0,
                                "mean_squared_error_limit": 0.0,
                            },
                        ],
                    }
                ],
            }
        }

    def test_loads_explicit_inventory_backed_case(self) -> None:
        case = runner.load_comparison_case(
            self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
        )
        self.assertEqual(case, comparison_case())

    def test_loads_five_level_reduced_scalar_case(self) -> None:
        record = self.suite["decoded_pixel_comparison"]["cases"][0]
        record["reference"] = "files/reduced-reference.pgx"
        record["resolution_reduction"] = 5
        case = runner.load_comparison_case(
            self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
        )
        self.assertFalse(case.output_window)
        self.assertEqual(case.resolution_reduction, 5)

        record["resolution_reduction"] = 6
        with self.assertRaisesRegex(runner.RunnerError, "supported integer range"):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )

    def test_loads_explicit_scalar_output_window(self) -> None:
        record = self.suite["decoded_pixel_comparison"]["cases"][0]
        record["output_window"] = True
        record["output_origin_x"] = 7
        record["output_origin_y"] = 9
        case = runner.load_comparison_case(
            self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
        )
        self.assertTrue(case.output_window)
        self.assertEqual((case.output_origin_x, case.output_origin_y), (7, 9))

    def test_rejects_scalar_origin_without_output_window(self) -> None:
        record = self.suite["decoded_pixel_comparison"]["cases"][0]
        record["output_origin_x"] = 1
        with self.assertRaisesRegex(
            runner.RunnerError, "full-component comparison cannot select an output origin"
        ):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )

        record["output_origin_x"] = 0
        record["output_window"] = "true"
        with self.assertRaisesRegex(runner.RunnerError, "flag is not Boolean"):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )

    def test_rejects_missing_or_unsafe_reference(self) -> None:
        self.suite["decoded_pixel_comparison"]["cases"][0]["reference"] = (
            "../escape.pgx"
        )
        with self.assertRaisesRegex(runner.common.RunnerError, "safe relative path"):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )
        self.suite["decoded_pixel_comparison"]["cases"][0]["reference"] = (
            "files/missing.pgx"
        )
        with self.assertRaisesRegex(
            runner.RunnerError, "absent from the locked inventory"
        ):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )

    def test_rejects_non_finite_limit(self) -> None:
        self.suite["decoded_pixel_comparison"]["cases"][0][
            "mean_squared_error_limit"
        ] = float("inf")
        with self.assertRaisesRegex(runner.RunnerError, "finite and non-negative"):
            runner.load_comparison_case(
                self.suite, self.inventory, self.lock, runner.DEFAULT_CASE
            )

    def test_loads_explicit_choice_group_semantics(self) -> None:
        selection = runner.load_comparison_selection(
            self.suite, self.inventory, self.lock, "project-authored/choice"
        )
        self.assertTrue(selection.is_choice_group)
        self.assertEqual(selection.minimum_passing, 1)
        self.assertEqual(
            [
                (
                    alternative.id,
                    alternative.output_window,
                    alternative.resolution_reduction,
                    alternative.output_origin_x,
                    alternative.output_origin_y,
                )
                for alternative in selection.alternatives
            ],
            [("window", True, 0, 1, 2), ("reduced", True, 1, 0, 0)],
        )

    def test_rejects_unbounded_choice_group(self) -> None:
        group = self.suite["decoded_pixel_comparison"]["choice_groups"][0]
        group["minimum_passing_alternatives"] = 3
        with self.assertRaisesRegex(runner.RunnerError, "supported integer range"):
            runner.load_comparison_selection(
                self.suite, self.inventory, self.lock, "project-authored/choice"
            )
        group["minimum_passing_alternatives"] = 1
        group["alternatives"][0]["resolution_reduction"] = 5
        selection = runner.load_comparison_selection(
            self.suite, self.inventory, self.lock, "project-authored/choice"
        )
        self.assertEqual(selection.alternatives[0].resolution_reduction, 5)
        group["alternatives"][0]["resolution_reduction"] = 6
        with self.assertRaisesRegex(runner.RunnerError, "supported integer range"):
            runner.load_comparison_selection(
                self.suite, self.inventory, self.lock, "project-authored/choice"
            )


    def test_selects_records_by_class_profile_and_decoder(self) -> None:
        class0 = runner.load_matching_selections(
            self.suite, self.inventory, self.lock, "0", 0, "J2K"
        )
        self.assertEqual(
            [selection.id for selection in class0],
            [runner.DEFAULT_CASE, "project-authored/choice"],
        )
        self.assertFalse(any(case.all_components for case in class0[0].alternatives))
        class1 = runner.load_matching_selections(
            self.suite, self.inventory, self.lock, "1", 0, "J2K"
        )
        self.assertEqual(
            [selection.id for selection in class1], ["project-authored/class1/component-2"]
        )
        self.assertTrue(class1[0].alternatives[0].all_components)
        self.assertEqual(class1[0].alternatives[0].component, 2)
        for scope in (("1", 1, "J2K"), ("1", 0, "HTJ2K"), ("1HF", 1, "J2K")):
            with self.assertRaisesRegex(runner.RunnerError, "has no Class"):
                runner.load_matching_selections(
                    self.suite, self.inventory, self.lock, *scope
                )

    def test_rejects_records_outside_their_class_semantics(self) -> None:
        plan = self.suite["decoded_pixel_comparison"]
        mutations = (
            (lambda: plan["cases"][0].__setitem__("component", 1), "first codestream component"),
            (lambda: plan["cases"][1].__setitem__("output_window", True), "whole components"),
            (lambda: plan["choice_groups"][0].__setitem__("compliance_class", "1"), "only to Class 0"),
            (lambda: plan["cases"][1].__setitem__("compliance_class", "1HF"), "outside Profile 1"),
            (lambda: plan["cases"][1].__setitem__("compliance_class", 1), "unknown compliance class"),
            (lambda: plan["cases"][1].__setitem__("profile", True), "supported integer range"),
            (lambda: plan["cases"][1].__setitem__("profile", 2), "supported integer range"),
            (lambda: plan["cases"][1].__setitem__("decoder", "JPH"), "unknown decoder family"),
            (lambda: plan["cases"][1].pop("decoder"), "unknown decoder family"),
            (lambda: plan["cases"][1].__setitem__("id", runner.DEFAULT_CASE), "repeats a case"),
            (lambda: plan["cases"][1].__setitem__("b_magb", 8), "only HTJ2K comparisons"),
            (
                lambda: plan["cases"][1].update(decoder="HTJ2K", b_magb=8),
                "declares B_MAGB and minimum M_MAGB",
            ),
            (
                lambda: plan["cases"][1].update(
                    decoder="HTJ2K", b_magb=75, minimum_m_magb=8
                ),
                "supported integer range",
            ),
        )
        pristine = copy.deepcopy(self.suite)
        for mutate, expected in mutations:
            with self.subTest(expected=expected):
                self.suite = copy.deepcopy(pristine)
                plan = self.suite["decoded_pixel_comparison"]
                mutate()
                with self.assertRaisesRegex(runner.RunnerError, expected):
                    runner.load_matching_selections(
                        self.suite, self.inventory, self.lock, "0", 0, "J2K"
                    )

def ht_main_header(rsiz: int, pcap: int, ccaps: list[int], *, sot: bool = True) -> bytes:
    """A project-authored main header carrying only SIZ and CAP fields."""
    siz_body = rsiz.to_bytes(2, "big") + bytes(36)
    cap_body = pcap.to_bytes(4, "big") + b"".join(c.to_bytes(2, "big") for c in ccaps)
    return (
        b"\xff\x4f"
        + b"\xff\x51" + (len(siz_body) + 2).to_bytes(2, "big") + siz_body
        + b"\xff\x50" + (len(cap_body) + 2).to_bytes(2, "big") + cap_body
        + (b"\xff\x90" + bytes(10) if sot else b"")
    )


class MagnitudeClaimTests(unittest.TestCase):
    PART15 = runner.PART15_PCAP_BIT

    def test_reads_part15_capabilities_from_cap(self) -> None:
        header = ht_main_header(0x4000, self.PART15, [0x0020 | 6])
        self.assertEqual(runner.parse_ht_capability(header), runner.HtCapability(True, 14))
        # A Part 2 entry precedes the Part 15 entry in increasing Part order.
        header = ht_main_header(0x4000, self.PART15 | (1 << 30), [0x0020, 3])
        self.assertEqual(runner.parse_ht_capability(header), runner.HtCapability(False, 11))
        # A later Part's entry follows it.
        header = ht_main_header(0x4000, self.PART15 | 1, [20, 0x0020])
        self.assertEqual(runner.parse_ht_capability(header), runner.HtCapability(False, 31))

    def test_b_magb_follows_the_parameter_mapping(self) -> None:
        self.assertEqual(
            [runner.b_magb_from_parameter(p) for p in (0, 1, 19, 20, 30, 31)],
            [8, 9, 27, 31, 71, 74],
        )

    def test_malformed_or_unsignalled_cap_fails_closed(self) -> None:
        for header, expected in (
            (ht_main_header(0, self.PART15, [3]), "lacks a signalled CAP"),
            (ht_main_header(0x4000, 1 << 30, [3]), "Part 15"),
            (ht_main_header(0x4000, self.PART15, [3, 4]), "Part 15"),
            (ht_main_header(0x4000, self.PART15, [3], sot=False), "ends before SOT"),
            (b"\xff\x51" + bytes(8), "does not begin with SOC"),
            (ht_main_header(0x4000, self.PART15, [3])[:-14], "truncated"),
        ):
            with self.subTest(expected=expected):
                with self.assertRaisesRegex(runner.RunnerError, expected):
                    runner.parse_ht_capability(header)

    def test_claim_must_cover_the_record(self) -> None:
        case = runner.dataclasses.replace(
            comparison_case(), decoder="HTJ2K", b_magb=14, minimum_m_magb=20
        )
        claims = runner.MagnitudeClaims(m_magb=19, htirv_m_magb=20)
        runner.require_magnitude_claim(case, runner.HtCapability(True, 14), claims)
        with self.assertRaisesRegex(runner.RunnerError, "above the reversible HT claim 19"):
            runner.require_magnitude_claim(case, runner.HtCapability(False, 14), claims)
        with self.assertRaisesRegex(runner.RunnerError, "catalogue records 14"):
            runner.require_magnitude_claim(case, runner.HtCapability(True, 15), claims)
        with self.assertRaisesRegex(runner.RunnerError, "magnitude bounds"):
            runner.require_magnitude_claim(
                comparison_case(), runner.HtCapability(True, 14), claims
            )


class WorkerTests(unittest.TestCase):
    def test_accepts_only_factual_aggregate_record(self) -> None:
        record = (
            "component=0 route=general-part1 width=2 height=2 samples=4 "
            "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
            "mean_squared_error_limit=0 passed=true"
        )
        result = runner.parse_worker_output(record, comparison_case())
        self.assertTrue(result.passed)
        self.assertEqual(result.route, "general-part1")
        with self.assertRaisesRegex(runner.RunnerError, "unexpected aggregate"):
            runner.parse_worker_output(record + " payload=forbidden", comparison_case())
        with self.assertRaisesRegex(runner.RunnerError, "unexpected aggregate"):
            runner.parse_worker_output(
                record.replace("route=general-part1 ", ""), comparison_case()
            )
        with self.assertRaisesRegex(runner.RunnerError, "unknown decode route"):
            runner.parse_worker_output(
                record.replace("general-part1", "oracle"), comparison_case()
            )

    def test_accepts_exactly_the_decoder_route_names(self) -> None:
        source = (
            SCRIPT.parents[1]
            / "crates"
            / "emuella-j2k-core"
            / "src"
            / "native_diagnostics.rs"
        ).read_text(encoding="utf-8")
        # Each `DecodeRoute::name` arm maps a variant to its record name.
        names = set(re.findall(r'=>\s*\{?\s*"([a-z0-9-]+)"', source))
        self.assertEqual(len(names), 2)
        self.assertEqual(runner.DECODE_ROUTES, names)
        record = (
            "component=0 route={} width=2 height=2 samples=4 "
            "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
            "mean_squared_error_limit=0 passed=true"
        )
        for name in sorted(names):
            result = runner.parse_worker_output(record.format(name), comparison_case())
            self.assertEqual(result.route, name)
        for retired in (
            "profile-scoped",
            "partial-profile-scoped",
            "algorithmic-htj2k",
            "jp2-presentation",
            "compatibility-crop",
            "owned-baseline",
            "part1-selective",
            "ht-lossy-full",
            "ht-lossless-native",
            "ht-lossy-partial",
        ):
            with self.assertRaisesRegex(runner.RunnerError, "unknown decode route"):
                runner.parse_worker_output(record.format(retired), comparison_case())

    def test_caller_owned_output_is_reported_only_when_requested(self) -> None:
        record = (
            "component=0 route=general-part1-domain-adapter width=2 height=2 samples=4 "
            "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
            "mean_squared_error_limit=0 passed=true"
        )
        window = runner.dataclasses.replace(comparison_case(), output_window=True)
        reduced = runner.dataclasses.replace(comparison_case(), resolution_reduction=1)
        self.assertIsNone(runner.parse_worker_output(record, window).output)
        with self.assertRaisesRegex(runner.RunnerError, "unexpected aggregate"):
            runner.parse_worker_output(record + " output=caller-owned", window)
        with self.assertRaisesRegex(runner.RunnerError, "unexpected aggregate"):
            runner.parse_worker_output(record, window, caller_owned_output=True)
        for case in (window, reduced):
            result = runner.parse_worker_output(
                record + " output=caller-owned", case, caller_owned_output=True
            )
            self.assertEqual(result.output, "caller-owned")
            with self.assertRaisesRegex(runner.RunnerError, "caller-owned planes"):
                runner.parse_worker_output(
                    record + " output=owned", case, caller_owned_output=True
                )
        # A full-resolution whole-component comparison may stay owned.
        self.assertEqual(
            runner.parse_worker_output(
                record + " output=owned", comparison_case(), caller_owned_output=True
            ).output,
            "owned",
        )
        with self.assertRaisesRegex(runner.RunnerError, "unknown output location"):
            runner.parse_worker_output(
                record + " output=oracle", window, caller_owned_output=True
            )

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys

                    output = (
                        " output=caller-owned" if "--caller-owned-output" in sys.argv else ""
                    )
                    print("component=0 route=general-part1-domain-adapter width=2 height=2 "
                          "samples=4 peak_error=0 mean_squared_error=0 peak_error_limit=0 "
                          "mean_squared_error_limit=0 passed=true" + output)
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            self.assertIsNone(runner.run_case(codec, root, window, 5.0).output)
            result = runner.run_case(codec, root, window, 5.0, caller_owned_output=True)
            self.assertEqual(result.output, "caller-owned")
            selection = runner.ComparisonSelection(window.id, 1, (window,), False)
            outcome = runner.run_selection(
                codec, root, selection, 5.0, caller_owned_output=True
            )
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                runner.print_outcome(outcome)
            self.assertIn("passed=true output=caller-owned\n", printed.getvalue())
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                runner.print_outcome(runner.run_selection(codec, root, selection, 5.0))
            self.assertNotIn("output=", printed.getvalue())

    def test_general_only_passes_the_flag_and_requires_the_general_route(self) -> None:
        record = (
            "component=0 route={} width=2 height=2 samples=4 "
            "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
            "mean_squared_error_limit=0 passed=true"
        )
        case = comparison_case()
        general = record.format("general-part1")
        self.assertEqual(
            runner.parse_worker_output(general, case, general_only=True).route,
            "general-part1",
        )
        for bounded in ("general-part1-domain-adapter",):
            self.assertEqual(
                runner.parse_worker_output(record.format(bounded), case).route, bounded
            )
            with self.assertRaisesRegex(runner.RunnerError, "general Part 1 path"):
                runner.parse_worker_output(
                    record.format(bounded), case, general_only=True
                )

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys

                    if "refused.j2k" in sys.argv[2]:
                        print("emuella-j2k: decode failed: general path refusal",
                              file=sys.stderr)
                        raise SystemExit(2)
                    route = "general-part1" if "--general-only" in sys.argv else "general-part1-domain-adapter"
                    print(f"component=0 route={route} width=2 height=2 samples=4 "
                          "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
                          "mean_squared_error_limit=0 passed=true")
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            self.assertEqual(
                runner.run_case(codec, root, case, 5.0).route, "general-part1-domain-adapter"
            )
            self.assertEqual(
                runner.run_case(codec, root, case, 5.0, general_only=True).route,
                "general-part1",
            )
            # A refusal of the general path is the comparison's failure.
            refused = runner.dataclasses.replace(case, input="files/refused.j2k")
            selection = runner.ComparisonSelection(
                "general", 1, (refused, case), False
            )
            outcome = runner.run_selection(codec, root, selection, 5.0, general_only=True)
            self.assertEqual(outcome.verdict, "pass")
            self.assertEqual([result.route for _, result in outcome.attempted], ["general-part1"])
            self.assertIn("general path refusal", outcome.failures[0][1])

    def test_max_threads_reaches_the_worker(self) -> None:
        case = comparison_case()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import pathlib
                    import sys

                    pathlib.Path(sys.argv[0] + ".argv").write_text("\\n".join(sys.argv[1:]))
                    print("component=0 route=general-part1 width=2 height=2 samples=4 "
                          "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
                          "mean_squared_error_limit=0 passed=true")
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            selection = runner.ComparisonSelection("threads", 1, (case,), False)
            outcome = runner.run_selection(codec, root, selection, 5.0, max_threads=8)
            self.assertEqual(outcome.verdict, "pass")
            argv = (root / "fake-codec.argv").read_text().split("\n")
            self.assertEqual(argv[argv.index("--max-threads") + 1], "8")
            runner.run_case(codec, root, case, 5.0)
            self.assertNotIn("--max-threads", (root / "fake-codec.argv").read_text())
        argv = ["runner", "--testdata", "testdata", "--max-threads"]
        with mock.patch.object(sys, "argv", [*argv, "8"]):
            self.assertEqual(runner.parse_args().max_threads, 8)
        with mock.patch.object(sys, "argv", argv[:-1]):
            self.assertIsNone(runner.parse_args().max_threads)
        for refused in ("0", "-1", "two"):
            with mock.patch.object(sys, "argv", [*argv, refused]), contextlib.redirect_stderr(
                io.StringIO()
            ):
                with self.assertRaises(SystemExit):
                    runner.parse_args()

    def test_general_only_excludes_caller_owned_output(self) -> None:
        argv = [
            "runner",
            "--testdata",
            "testdata",
            "--general-only",
            "--caller-owned-output",
        ]
        with mock.patch.object(sys, "argv", argv), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                runner.parse_args()
        with mock.patch.object(sys, "argv", argv[:-1]):
            self.assertTrue(runner.parse_args().general_only)

    def test_worker_isolated_with_finite_timeout(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys
                    import time

                    if "timeout.j2k" in sys.argv[2]:
                        time.sleep(60)
                    # Report the route by the comparison flags the runner sent.
                    if "--all-components" in sys.argv:
                        route = "general-part1"
                    elif "--before-component-transform" in sys.argv:
                        route = "general-part1-domain-adapter"
                    else:
                        route = "unexpected-flags"
                    print(f"component=0 route={route} width=2 height=2 samples=4 "
                          "peak_error=0 mean_squared_error=0 peak_error_limit=0 "
                          "mean_squared_error_limit=0 passed=true")
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            case = comparison_case()
            result = runner.run_case(codec, root, case, 60.0)
            self.assertTrue(result.passed)
            # Class 0 compares the codestream component; Class 1 the image's.
            self.assertEqual(result.route, "general-part1-domain-adapter")
            class1 = runner.dataclasses.replace(case, compliance_class="1")
            self.assertEqual(runner.run_case(codec, root, class1, 60.0).route, "general-part1")
            class1hf = runner.dataclasses.replace(case, compliance_class="1HF")
            self.assertFalse(class1hf.before_component_transform)
            timed = runner.dataclasses.replace(case, input="files/timeout.j2k")
            with self.assertRaisesRegex(runner.RunnerError, "finite timeout"):
                runner.run_case(codec, root, timed, 0.1)


class SelectionTests(unittest.TestCase):
    def test_verdicts_distinguish_pass_fail_and_error(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys

                    name = sys.argv[2]
                    if "error" in name:
                        print("emuella-j2k: decode failed: fixture", file=sys.stderr)
                        raise SystemExit(2)
                    peak = 3 if "fail" in name else 0
                    passed = peak == 0
                    print(f"component=0 route=general-part1 width=2 height=2 "
                          f"samples=4 peak_error={peak} mean_squared_error=0 "
                          "peak_error_limit=0 mean_squared_error_limit=0 "
                          f"passed={str(passed).lower()}")
                    raise SystemExit(0 if passed else 2)
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            case = comparison_case()

            def outcome(*inputs: str, minimum: int = 1) -> runner.SelectionOutcome:
                alternatives = tuple(
                    runner.dataclasses.replace(case, id=name, input=f"files/{name}.j2k")
                    for name in inputs
                )
                selection = runner.ComparisonSelection(
                    "fixture", minimum, alternatives, len(alternatives) > 1
                )
                return runner.run_selection(codec, root, selection, 5.0)

            self.assertEqual(outcome("pass").verdict, "pass")
            self.assertEqual(outcome("fail").verdict, "fail")
            self.assertEqual(outcome("error").verdict, "error")
            group = outcome("error", "fail", "pass", "unreached")
            self.assertEqual(group.verdict, "pass")
            self.assertEqual(
                [attempted.id for attempted, _ in group.attempted], ["fail", "pass"]
            )
            self.assertEqual([failed.id for failed, _ in group.failures], ["error"])
            self.assertEqual(outcome("pass", "fail", minimum=2).verdict, "fail")


if __name__ == "__main__":
    unittest.main()
