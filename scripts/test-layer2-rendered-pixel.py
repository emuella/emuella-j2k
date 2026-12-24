#!/usr/bin/env python3
"""Self-contained tests for the rendered-pixel Layer 2 runner."""

from __future__ import annotations

import argparse
import contextlib
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import textwrap
import unittest
from unittest import mock


sys.dont_write_bytecode = True
SCRIPT = Path(__file__).with_name("run-layer2-rendered-pixel.py")
SPEC = importlib.util.spec_from_file_location("rendered_pixel_runner", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
runner = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = runner
SPEC.loader.exec_module(runner)


def rendered_record() -> dict[str, object]:
    return {
        "id": "annex-g/project-authored",
        "input": "files/input.jp2",
        "reference": "files/reference.tif",
        "width": 3,
        "height": 5,
        "components": 3,
        "bits_per_sample": 8,
        "rendered_colour_space": "sRGB",
        "reference_layout": "tiff-rgb-u8-contiguous",
        "peak_error_limit": 4,
    }


def rendered_case() -> runner.RenderedCase:
    return runner.RenderedCase(
        id="annex-g/project-authored",
        input="files/input.jp2",
        reference="files/reference.tif",
        width=3,
        height=5,
        components=3,
        peak_error_limit=4,
    )


def jph_record(component: int | None = None) -> dict[str, object]:
    record: dict[str, object] = {
        "id": "annex-g/jph/project-authored",
        "reference": "files/reference.tif",
        "width": 3,
        "height": 5,
        "components": 3,
        "bits_per_sample": 8,
        "rendered_colour_space": "sRGB",
        "reference_layout": "tiff-rgb-u8-contiguous",
        "peak_error_limit": 4,
        "variants": [
            {"input": "files/input_b11.jph", "b_magb": 11},
            {"input": "files/input_b15.jph", "b_magb": 15},
        ],
    }
    if component is not None:
        record.update(
            id=f"annex-g/jph/project-authored/component-{component}",
            reference=f"files/reference_{component}.pgm",
            component=component,
            components=1,
            rendered_colour_space="none",
            reference_layout="pgm-grey-u8",
            peak_error_limit=0,
        )
    return record


def plan_of(*cases: runner.RenderedCase, not_applicable=()) -> runner.RenderedPlan:
    return runner.RenderedPlan(tuple(cases), tuple(not_applicable))


class ContractTests(unittest.TestCase):
    def setUp(self) -> None:
        self.lock = runner.common.Lock(
            "0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64
        )
        self.suite = {
            "rendered_pixel_comparison": {
                "pack_id": "pack",
                "standard": "project-authored authority fixture",
                "clauses": ["fixture"],
                "retrieval_commit": "3" * 40,
                "cases": [rendered_record()],
            }
        }
        self.inventory = {
            "assets": [
                {"path": "files/input.jp2"},
                {"path": "files/reference.tif"},
                {"path": "files/input_b11.jph"},
                {"path": "files/input_b15.jph"},
                {"path": "files/reference_0.pgm"},
                {"path": "files/reference_1.pgm"},
            ]
        }

    def test_loads_only_the_exact_inventory_backed_contract(self) -> None:
        self.assertEqual(
            runner.load_rendered_cases(self.suite, self.inventory, self.lock),
            plan_of(rendered_case()),
        )

    def test_selects_the_greatest_jph_variant_within_the_declared_m_magb(self) -> None:
        plan = self.suite["rendered_pixel_comparison"]
        plan["jph_cases"] = [jph_record(), jph_record(0), jph_record(1)]

        def jph_case(b_magb: int, component: int | None = None) -> runner.RenderedCase:
            return runner.RenderedCase(
                id="annex-g/jph/project-authored"
                + ("" if component is None else f"/component-{component}"),
                input=f"files/input_b{b_magb}.jph",
                reference="files/reference.tif"
                if component is None
                else f"files/reference_{component}.pgm",
                width=3,
                height=5,
                components=3 if component is None else 1,
                peak_error_limit=4 if component is None else 0,
                b_magb=b_magb,
                component=component,
            )

        for m_magb, b_magb in [(11, 11), (14, 11), (15, 15), (26, 15)]:
            with self.subTest(m_magb=m_magb):
                self.assertEqual(
                    runner.load_rendered_cases(self.suite, self.inventory, self.lock, m_magb),
                    plan_of(
                        rendered_case(),
                        jph_case(b_magb),
                        jph_case(b_magb, 0),
                        jph_case(b_magb, 1),
                    ),
                )
        self.assertEqual(
            runner.load_rendered_cases(self.suite, self.inventory, self.lock, 10),
            plan_of(
                rendered_case(),
                not_applicable=[
                    "annex-g/jph/project-authored",
                    "annex-g/jph/project-authored/component-0",
                    "annex-g/jph/project-authored/component-1",
                ],
            ),
        )

    def test_rejects_jph_variant_component_and_reference_drift(self) -> None:
        plan = self.suite["rendered_pixel_comparison"]

        def rejects(record: dict[str, object], diagnostic: str) -> None:
            plan["jph_cases"] = [record]
            with self.assertRaisesRegex(runner.RunnerError, diagnostic):
                runner.load_rendered_cases(self.suite, self.inventory, self.lock, 26)

        record = jph_record()
        record["variants"] = list(reversed(record["variants"]))
        rejects(record, "strictly increasing")
        record = jph_record()
        record["variants"][1]["b_magb"] = 11
        rejects(record, "strictly increasing")
        record = jph_record()
        record["variants"][1]["input"] = "files/input_b11.jph"
        record["variants"][1]["b_magb"] = 12
        rejects(record, "repeats a variant input")
        record = jph_record()
        record["variants"] = []
        rejects(record, "lacks variants")
        record = jph_record()
        record["variants"][0]["extra"] = True
        rejects(record, "variant has an unexpected")
        record = jph_record()
        record["variants"][0]["input"] = "files/input.jp2"
        rejects(record, "not a .jph file")
        record = jph_record()
        record["input"] = "files/input_b11.jph"
        rejects(record, "JPH case has an unexpected")
        record = jph_record()
        record["component"] = 0
        rejects(record, "not a .pgm file")
        record = jph_record(0)
        record["rendered_colour_space"] = "sRGB"
        rejects(record, "PGM-grey-u8")
        record = jph_record(0)
        record["components"] = 3
        rejects(record, "PGM-grey-u8")
        record = jph_record(0)
        record["component"] = 16384
        rejects(record, "integer range")
        record = jph_record()
        record["reference_layout"] = "pgm-grey-u8"
        rejects(record, "RGB-u8-contiguous")

        plan["jph_cases"] = [jph_record(0), dict(jph_record(0), id="annex-g/other")]
        with self.assertRaisesRegex(runner.RunnerError, "repeats a reference"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock, 26)
        plan["jph_cases"] = [
            jph_record(0),
            dict(jph_record(0), id="annex-g/other", reference="files/reference_1.pgm"),
        ]
        with self.assertRaisesRegex(runner.RunnerError, "repeats a component case"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock, 26)
        plan["jph_cases"] = [jph_record(), dict(jph_record(0), id="annex-g/project-authored")]
        with self.assertRaisesRegex(runner.RunnerError, "case ID is repeated"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock, 26)
        plan["jph_cases"] = []
        with self.assertRaisesRegex(runner.RunnerError, "empty JPH case list"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock, 26)

    def test_rejects_any_other_plan_key(self) -> None:
        plan = self.suite["rendered_pixel_comparison"]
        plan["unexpected"] = []
        with self.assertRaisesRegex(runner.RunnerError, "exact rendered-pixel plan shape"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)
        del plan["unexpected"], plan["cases"]
        with self.assertRaisesRegex(runner.RunnerError, "exact rendered-pixel plan shape"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)

    def test_rejects_schema_metadata_and_inventory_drift(self) -> None:
        cases = self.suite["rendered_pixel_comparison"]["cases"]
        record = cases[0]
        mutations = [
            ("unexpected", True, "schema shape"),
            ("components", 4, "RGB-u8-contiguous"),
            ("input", "files/input_b11.jph", "not a .jp2 file"),
            ("bits_per_sample", 16, "RGB-u8-contiguous"),
            ("rendered_colour_space", "unknown", "RGB-u8-contiguous"),
            ("reference_layout", "raw", "RGB-u8-contiguous"),
            ("peak_error_limit", float("inf"), "integer range"),
            ("width", 0, "integer range"),
        ]
        for key, value, diagnostic in mutations:
            with self.subTest(key=key):
                original = record.get(key)
                record[key] = value
                with self.assertRaisesRegex(runner.RunnerError, diagnostic):
                    runner.load_rendered_cases(self.suite, self.inventory, self.lock)
                if original is None:
                    del record[key]
                else:
                    record[key] = original

        record["reference"] = "files/missing.tif"
        with self.assertRaisesRegex(runner.RunnerError, "absent from the locked inventory"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)
        record["reference"] = "../escape.tif"
        with self.assertRaisesRegex(runner.common.RunnerError, "safe relative path"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)

    def test_rejects_duplicate_case_input_reference_and_inventory_paths(self) -> None:
        plan = self.suite["rendered_pixel_comparison"]
        plan["cases"].append(dict(rendered_record(), id="annex-g/second"))
        with self.assertRaisesRegex(runner.RunnerError, "repeats an input"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)
        plan["cases"].pop()
        self.inventory["assets"].append({"path": "files/input.jp2"})
        with self.assertRaisesRegex(runner.RunnerError, "repeats an asset"):
            runner.load_rendered_cases(self.suite, self.inventory, self.lock)

    def test_rejects_case_ids_that_are_not_report_safe_catalogue_tokens(self) -> None:
        record = self.suite["rendered_pixel_comparison"]["cases"][0]
        for case_id in [
            "",
            "Uppercase",
            " leading",
            "trailing ",
            "annex-g/injected\nsummary",
            "annex-g/control\x1b",
            "annex-g/non-ascii-é",
            "../escape",
            "annex-g/../escape",
            "/absolute",
            "trailing/",
        ]:
            with self.subTest(case_id=repr(case_id)):
                record["id"] = case_id
                with self.assertRaisesRegex(runner.RunnerError, "report-safe catalogue ID"):
                    runner.load_rendered_cases(self.suite, self.inventory, self.lock)


class ClaimTests(unittest.TestCase):
    CLAIM = textwrap.dedent(
        """\
        [decoded_pixel_qualification]
        m_magb = 27
        htirv_m_magb = 26

        [rendered_pixel_qualification]
        restricted_icc_cases = ["annex-g/jp2/file5", "annex-g/jph/file5"]
        """
    )

    def load(self, text: str, m_magb: int | None = None) -> runner.RenderedClaim:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "lock.toml"
            path.write_text(text, encoding="utf-8")
            return runner.load_claim(path, m_magb)

    def test_defaults_to_the_lowest_magnitude_claim_and_reads_blocked_cases(self) -> None:
        self.assertEqual(
            self.load(self.CLAIM),
            runner.RenderedClaim(
                26, frozenset({"annex-g/jp2/file5", "annex-g/jph/file5"})
            ),
        )
        self.assertEqual(self.load(self.CLAIM, 11).m_magb, 11)

    def test_rejects_declared_claims_beyond_the_lock_and_malformed_claims(self) -> None:
        for m_magb in [0, 27, True]:
            with self.subTest(m_magb=m_magb):
                with self.assertRaisesRegex(runner.RunnerError, "declared M_MAGB"):
                    self.load(self.CLAIM, m_magb)
        for old, new, diagnostic in [
            ("m_magb = 27", "m_magb = 0", "m_magb claim"),
            ('"annex-g/jph/file5"]', '"annex-g/jp2/file5"]', "unique case list"),
            ('"annex-g/jph/file5"]', '"Annex G"]', "report-safe"),
            ("restricted_icc_cases", "blocked", "exact rendered-pixel qualification"),
            ("[rendered_pixel_qualification]", "[other]", "exact rendered-pixel qualification"),
            ("[decoded_pixel_qualification]", "[other_claim]", "decoded-pixel qualification"),
        ]:
            with self.subTest(diagnostic=diagnostic):
                with self.assertRaisesRegex(runner.RunnerError, diagnostic):
                    self.load(self.CLAIM.replace(old, new, 1))


class WorkerTests(unittest.TestCase):
    def test_accepts_only_the_deterministic_aggregate_record(self) -> None:
        output = (
            "components=3 route=general-part1-domain-adapter width=3 height=5 samples=45 peak=4 limit=4 passed=true"
        )
        self.assertTrue(runner.parse_worker_output(output, rendered_case()).passed)
        for malformed in [
            output + " payload=forbidden",
            output + " peak=4",
            output.replace("samples=45", "samples=44"),
            output.replace("passed=true", "passed=false"),
            output.replace("peak=4", "peak=-1"),
            output.replace("peak=4", "peak=256").replace("passed=true", "passed=false"),
            output.replace("route=general-part1-domain-adapter ", ""),
            output.replace("general-part1-domain-adapter", "profile-scoped"),
        ]:
            with self.assertRaises(runner.RunnerError):
                runner.parse_worker_output(malformed, rendered_case())

    def test_invokes_only_the_dedicated_worker_with_a_finite_timeout(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_path = root / "input.jp2"
            reference_path = root / "reference.tif"
            input_path.write_bytes(b"project-authored input")
            reference_path.write_bytes(b"project-authored reference")
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys
                    import time

                    assert sys.argv[1] == "compare-rendered-tiff-rgb"
                    assert sys.argv[2].endswith("input.jp2")
                    assert sys.argv[3].endswith("reference.tif")
                    if "--timeout-probe" in sys.argv:
                        time.sleep(60)
                    print("components=3 route=general-part1-domain-adapter width=3 height=5 samples=45 peak=4 limit=4 passed=true")
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            result = runner.run_case(
                codec, input_path, reference_path, rendered_case(), 60.0
            )
            self.assertTrue(result.passed)

            sleeper = root / "sleep-codec"
            sleeper.write_text(
                "#!/usr/bin/env python3\nimport time\ntime.sleep(60)\n",
                encoding="utf-8",
            )
            sleeper.chmod(0o755)
            with self.assertRaisesRegex(runner.RunnerError, "finite timeout"):
                runner.run_case(
                    sleeper, input_path, reference_path, rendered_case(), 0.05
                )

    def test_scrubs_asset_paths_from_worker_diagnostics(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            input_path = root / "secret-input.jp2"
            reference_path = root / "secret-reference.tif"
            codec = root / "fake-codec"
            codec.write_text(
                "#!/bin/sh\nprintf '%s\\n' \"cannot open $2 or $3\" >&2\nexit 2\n",
                encoding="utf-8",
            )
            codec.chmod(0o755)
            with self.assertRaises(runner.RunnerError) as caught:
                runner.run_case(
                    codec, input_path, reference_path, rendered_case(), 60.0
                )
            diagnostic = str(caught.exception)
            self.assertNotIn(str(input_path), diagnostic)
            self.assertNotIn(str(reference_path), diagnostic)
            self.assertIn("<asset>", diagnostic)

    def test_preserves_an_out_of_limit_aggregate_as_a_failed_result(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = root / "fake-codec"
            codec.write_text(
                "#!/bin/sh\n"
                "printf '%s\\n' 'components=3 route=general-part1-domain-adapter width=3 height=5 samples=45 peak=5 limit=4 passed=false'\n"
                "printf '%s\\n' 'rendered samples exceed the comparison limit' >&2\n"
                "exit 2\n",
                encoding="utf-8",
            )
            codec.chmod(0o755)
            result = runner.run_case(
                codec,
                root / "input.jp2",
                root / "reference.tif",
                rendered_case(),
                0.5,
            )
            self.assertFalse(result.passed)
            self.assertEqual(result.peak, 5)


    def component_case(self) -> runner.RenderedCase:
        return runner.RenderedCase(
            id="annex-g/jph/project-authored/component-2",
            input="files/input_b11.jph",
            reference="files/reference_2.pgm",
            width=3,
            height=5,
            components=1,
            peak_error_limit=0,
            b_magb=11,
            component=2,
        )

    def test_accepts_only_the_component_aggregate_record(self) -> None:
        output = "component=2 route=general-part1-domain-adapter width=3 height=5 samples=15 peak=0 limit=0 passed=true"
        result = runner.parse_worker_output(output, self.component_case())
        self.assertEqual(result, runner.RenderedResult(1, "general-part1-domain-adapter", 3, 5, 15, 0, 0, True))
        for malformed in [
            output.replace("component=2", "component=1"),
            output.replace("component=2", "components=1"),
            output.replace("samples=15", "samples=45"),
        ]:
            with self.assertRaises(runner.RunnerError):
                runner.parse_worker_output(malformed, self.component_case())

    def fake_codec(
        self, root: Path, stdout: str, code: int, *, diagnostic: bool = True
    ) -> Path:
        codec = root / "fake-codec"
        stderr = 'print("diagnostic", file=sys.stderr)' if diagnostic else ""
        codec.write_text(
            textwrap.dedent(
                f"""\
                #!/usr/bin/env python3
                import pathlib
                import sys

                pathlib.Path(sys.argv[0] + ".argv").write_text("\\n".join(sys.argv[1:]))
                print({stdout!r})
                {stderr}
                raise SystemExit({code})
                """
            ),
            encoding="utf-8",
        )
        codec.chmod(0o755)
        return codec

    def test_invokes_the_component_worker_for_a_component_case(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = self.fake_codec(
                root, "component=2 route=general-part1-domain-adapter width=3 height=5 samples=15 peak=0 limit=0 passed=true", 0
            )
            with self.assertRaisesRegex(runner.RunnerError, "exit state"):
                runner.run_case(
                    codec, root / "input.jph", root / "ref.pgm", self.component_case(), 5.0
                )
            self.assertEqual(
                (root / "fake-codec.argv").read_text().split("\n"),
                [
                    "compare-component-pgm",
                    str(root / "input.jph"),
                    str(root / "ref.pgm"),
                    "--component",
                    "2",
                    "--width",
                    "3",
                    "--height",
                    "5",
                    "--peak-error-limit",
                    "0",
                ],
            )

    def test_general_only_reaches_both_workers_and_requires_the_general_route(self) -> None:
        general = "components=3 route=general-part1 width=3 height=5 samples=45 peak=0 limit=4 passed=true"
        bounded = general.replace("general-part1", "general-part1-domain-adapter")
        self.assertEqual(
            runner.parse_worker_output(general, rendered_case(), general_only=True).route,
            "general-part1",
        )
        with self.assertRaisesRegex(runner.RunnerError, "general presentation"):
            runner.parse_worker_output(bounded, rendered_case(), general_only=True)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            arguments = (root / "input.jp2", root / "reference.tif", rendered_case(), 5.0)
            codec = self.fake_codec(root, general, 0, diagnostic=False)
            self.assertEqual(
                runner.run_case(codec, *arguments, general_only=True).route,
                "general-part1",
            )
            self.assertEqual(
                (root / "fake-codec.argv").read_text().split("\n")[-1], "--general-only"
            )
            runner.run_case(codec, *arguments)
            self.assertNotIn("--general-only", (root / "fake-codec.argv").read_text())
            codec = self.fake_codec(root, bounded, 0, diagnostic=False)
            with self.assertRaisesRegex(runner.RunnerError, "general presentation"):
                runner.run_case(codec, *arguments, general_only=True)
            component = "component=2 route=general-part1 width=3 height=5 samples=15 peak=0 limit=0 passed=true"
            codec = self.fake_codec(root, component, 0, diagnostic=False)
            result = runner.run_case(
                codec, root / "input.jph", root / "ref.pgm", self.component_case(), 5.0,
                general_only=True,
            )
            self.assertEqual(result.route, "general-part1")
            argv = (root / "fake-codec.argv").read_text().split("\n")
            self.assertEqual((argv[0], argv[-1]), ("compare-component-pgm", "--general-only"))

    def test_max_threads_reaches_both_workers(self) -> None:
        rendered = "components=3 route=general-part1 width=3 height=5 samples=45 peak=0 limit=4 passed=true"
        component = "component=2 route=general-part1 width=3 height=5 samples=15 peak=0 limit=0 passed=true"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            codec = self.fake_codec(root, rendered, 0, diagnostic=False)
            arguments = (root / "input.jp2", root / "reference.tif", rendered_case(), 5.0)
            runner.run_case(codec, *arguments, general_only=True, max_threads=8)
            argv = (root / "fake-codec.argv").read_text().split("\n")
            self.assertEqual(argv[0], "compare-rendered-tiff-rgb")
            self.assertEqual(argv[-3:], ["--general-only", "--max-threads", "8"])
            runner.run_case(codec, *arguments)
            self.assertNotIn("--max-threads", (root / "fake-codec.argv").read_text())
            codec = self.fake_codec(root, component, 0, diagnostic=False)
            runner.run_case(
                codec, root / "input.jph", root / "ref.pgm", self.component_case(), 5.0,
                max_threads=3,
            )
            argv = (root / "fake-codec.argv").read_text().split("\n")
            self.assertEqual((argv[0], argv[-2:]), ("compare-component-pgm", ["--max-threads", "3"]))
        argv = ["runner", "--testdata", "testdata", "--max-threads"]
        with mock.patch.object(sys, "argv", [*argv, "8"]):
            self.assertEqual(runner.parse_args().max_threads, 8)
        with mock.patch.object(sys, "argv", [*argv, "0"]), contextlib.redirect_stderr(
            io.StringIO()
        ):
            with self.assertRaises(SystemExit):
                runner.parse_args()

    def test_reports_a_typed_colour_refusal_only_for_a_blocked_case(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            arguments = (root / "input.jp2", root / "reference.tif", rendered_case(), 5.0)
            codec = self.fake_codec(root, "refused=unsupported feature=ColorModel", 2)
            self.assertIsNone(runner.run_case(codec, *arguments, True))
            with self.assertRaisesRegex(runner.RunnerError, "does not block"):
                runner.run_case(codec, *arguments)
            codec = self.fake_codec(root, "refused=unsupported feature=Mct", 2)
            with self.assertRaisesRegex(runner.RunnerError, "does not block .*Mct"):
                runner.run_case(codec, *arguments, True)
            codec = self.fake_codec(root, "refused=unsupported feature=ColorModel", 0)
            with self.assertRaisesRegex(runner.RunnerError, "does not block"):
                runner.run_case(codec, *arguments, True)
            codec = self.fake_codec(
                root, "components=3 route=general-part1-domain-adapter width=3 height=5 samples=45 peak=0 limit=4 passed=true", 0
            )
            with self.assertRaisesRegex(runner.RunnerError, "did not refuse"):
                runner.run_case(codec, *arguments, True)


class ResolutionAndExecutionTests(unittest.TestCase):
    def test_resolution_rejects_symlinks_and_escape(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            (root / "files").mkdir()
            outside = root.parent / f"{root.name}-outside"
            outside.write_bytes(b"outside")
            try:
                (root / "files/link.jp2").symlink_to(outside)
                with self.assertRaisesRegex(runner.RunnerError, "inside the verified pack"):
                    runner.resolve_inventory_path(root, "files/link.jp2", "rendered input")
            finally:
                outside.unlink()

    def test_execute_uses_preflight_cleanliness_integrity_and_snapshot_checks(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            testdata = root / "testdata"
            pack_root = root / "pack"
            (pack_root / "files").mkdir(parents=True)
            input_path = pack_root / "files/input.jp2"
            reference_path = pack_root / "files/reference.tif"
            input_path.write_bytes(b"project-authored input")
            reference_path.write_bytes(b"project-authored reference")
            for name in [
                "blocked.jp2",
                "blocked.tif",
                "input_b11.jph",
                "input_b15.jph",
                "reference_0.pgm",
            ]:
                (pack_root / "files" / name).write_bytes(b"project-authored")
            codec = root / "fake-codec"
            codec.write_text(
                textwrap.dedent(
                    """\
                    #!/usr/bin/env python3
                    import sys

                    if sys.argv[2].endswith("blocked.jp2"):
                        print("refused=unsupported feature=ColorModel")
                        raise SystemExit(2)
                    if sys.argv[1] == "compare-component-pgm":
                        assert sys.argv[2].endswith("input_b11.jph")
                        print("component=0 route=general-part1-domain-adapter width=3 height=5 samples=15 peak=0 limit=0 passed=true")
                    else:
                        print("components=3 route=general-part1-domain-adapter width=3 height=5 samples=45 peak=4 limit=4 passed=true")
                    """
                ),
                encoding="utf-8",
            )
            codec.chmod(0o755)
            lock = runner.common.Lock(
                "0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64
            )
            suite = {
                "rendered_pixel_comparison": {
                    "pack_id": "pack",
                    "standard": "project-authored authority fixture",
                    "clauses": ["fixture"],
                    "retrieval_commit": "3" * 40,
                    "cases": [
                        rendered_record(),
                        dict(
                            rendered_record(),
                            id="annex-g/blocked",
                            input="files/blocked.jp2",
                            reference="files/blocked.tif",
                        ),
                    ],
                    "jph_cases": [
                        jph_record(),
                        dict(jph_record(0), variants=[jph_record()["variants"][0]]),
                    ],
                }
            }
            inventory = {
                "assets": [
                    {"path": f"files/{name}"}
                    for name in [
                        "input.jp2",
                        "reference.tif",
                        "blocked.jp2",
                        "blocked.tif",
                        "input_b11.jph",
                        "input_b15.jph",
                        "reference_0.pgm",
                    ]
                ]
            }
            claim = runner.RenderedClaim(26, frozenset({"annex-g/blocked"}))
            identity = runner.common.CodecIdentity(codec, "4" * 64, None, None)
            snapshot = runner.common.CodecSnapshot(codec, "4" * 64)
            arguments = argparse.Namespace(
                lock=root / "lock.toml",
                testdata=testdata,
                pack_root=pack_root,
                codec=codec,
                unbound_codec=True,
                timeout_seconds=5.0,
                case=None,
                m_magb=None,
                general_only=False,
                max_threads=None,
            )
            events: list[str] = []

            @contextlib.contextmanager
            def snapshot_context(_identity):
                events.append("snapshot")
                yield snapshot

            with (
                mock.patch.object(runner.common, "load_lock", return_value=lock),
                mock.patch.object(runner, "load_claim", return_value=claim) as load_claim,
                mock.patch.object(
                    runner.common,
                    "verify_catalogue_checkout",
                    side_effect=lambda *_: events.append("catalogue-clean"),
                ) as verify_catalogue,
                mock.patch.object(
                    runner.common,
                    "validate_contract",
                    return_value=(suite, {}, inventory, [], pack_root),
                ),
                mock.patch.object(
                    runner.common,
                    "verify_materialisation",
                    side_effect=lambda *_: (events.append("materialisation") or (2, 48)),
                ) as verify_materialisation,
                mock.patch.object(
                    runner.common, "inspect_codec_identity", return_value=identity
                ) as inspect_identity,
                mock.patch.object(runner.common, "snapshot_codec", snapshot_context),
                mock.patch.object(runner.common, "print_codec_identity"),
                mock.patch.object(
                    runner.common,
                    "verify_codec_identity_unchanged",
                    side_effect=lambda *_: events.append("codec-unchanged"),
                ) as verify_unchanged,
            ):
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    self.assertEqual(runner.execute(arguments), 0)

            self.assertEqual(
                events,
                ["catalogue-clean", "materialisation", "snapshot", "codec-unchanged"],
            )
            verify_catalogue.assert_called_once()
            verify_materialisation.assert_called_once()
            inspect_identity.assert_called_once_with(codec, True)
            verify_unchanged.assert_called_once_with(identity)
            load_claim.assert_called_once_with(arguments.lock.resolve(), None)
            report = output.getvalue()
            self.assertIn(
                "pack=pack@1 case=annex-g/project-authored components=3 route=general-part1-domain-adapter width=3", report
            )
            self.assertIn(
                "pack=pack@1 case=annex-g/blocked status=blocked reason=restricted-icc",
                report,
            )
            self.assertIn(
                "pack=pack@1 case=annex-g/jph/project-authored b_magb=15 components=3",
                report,
            )
            self.assertIn(
                "case=annex-g/jph/project-authored/component-0 b_magb=11 component=0 route=general-part1-domain-adapter "
                "width=3 height=5 samples=15 peak=0 limit=0 passed=true",
                report,
            )
            self.assertIn(
                "summary m_magb=26 cases=4 passed=3 failed=0 blocked=1 not_applicable=0",
                report,
            )
            self.assertNotIn("files/", report)

            # A blocked case must name a case of the plan.
            missing = runner.RenderedClaim(26, frozenset({"annex-g/absent"}))
            with (
                mock.patch.object(runner.common, "load_lock", return_value=lock),
                mock.patch.object(runner, "load_claim", return_value=missing),
                mock.patch.object(runner.common, "verify_catalogue_checkout"),
                mock.patch.object(
                    runner.common,
                    "validate_contract",
                    return_value=(suite, {}, inventory, [], pack_root),
                ),
                mock.patch.object(runner.common, "inspect_codec_identity") as inspect_identity,
            ):
                with self.assertRaisesRegex(runner.RunnerError, "does not contain"):
                    runner.execute(arguments)
            inspect_identity.assert_not_called()

            # Below every variant a JPH case is reported as not applicable.
            arguments.case = "annex-g/jph/project-authored"
            low = runner.RenderedClaim(10, frozenset())
            with (
                mock.patch.object(runner.common, "load_lock", return_value=lock),
                mock.patch.object(runner, "load_claim", return_value=low),
                mock.patch.object(runner.common, "verify_catalogue_checkout"),
                mock.patch.object(
                    runner.common,
                    "validate_contract",
                    return_value=(suite, {}, inventory, [], pack_root),
                ),
                mock.patch.object(runner.common, "verify_materialisation", return_value=(7, 1)),
                mock.patch.object(
                    runner.common, "inspect_codec_identity", return_value=identity
                ),
                mock.patch.object(runner.common, "snapshot_codec", snapshot_context),
                mock.patch.object(runner.common, "print_codec_identity"),
                mock.patch.object(runner.common, "verify_codec_identity_unchanged"),
            ):
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    self.assertEqual(runner.execute(arguments), 0)
            self.assertIn(
                "case=annex-g/jph/project-authored status=not-applicable m_magb=10",
                output.getvalue(),
            )
            self.assertIn("cases=0 passed=0 failed=0 blocked=0 not_applicable=1", output.getvalue())

            arguments.case = "annex-g/absent"
            with (
                mock.patch.object(runner.common, "load_lock", return_value=lock),
                mock.patch.object(runner, "load_claim", return_value=claim),
                mock.patch.object(runner.common, "verify_catalogue_checkout"),
                mock.patch.object(
                    runner.common,
                    "validate_contract",
                    return_value=(suite, {}, inventory, [], pack_root),
                ),
                mock.patch.object(runner.common, "inspect_codec_identity") as inspect_identity,
            ):
                with self.assertRaisesRegex(runner.RunnerError, "no such case"):
                    runner.execute(arguments)
            inspect_identity.assert_not_called()

    def test_integrity_failure_prevents_codec_identity_or_invocation(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            arguments = argparse.Namespace(
                lock=root / "lock.toml",
                testdata=root / "testdata",
                pack_root=root / "pack",
                codec=root / "codec",
                unbound_codec=True,
                timeout_seconds=1.0,
                case=None,
                m_magb=None,
                general_only=False,
                max_threads=None,
            )
            lock = runner.common.Lock(
                "0" * 40, "suite", 1, "pack", "1", "1" * 64, "2" * 64
            )
            suite = {
                "rendered_pixel_comparison": {
                    "pack_id": "pack",
                    "standard": "fixture",
                    "clauses": ["fixture"],
                    "retrieval_commit": "3" * 40,
                    "cases": [rendered_record()],
                }
            }
            inventory = {
                "assets": [
                    {"path": "files/input.jp2"},
                    {"path": "files/reference.tif"},
                ]
            }
            with (
                mock.patch.object(runner.common, "load_lock", return_value=lock),
                mock.patch.object(
                    runner, "load_claim", return_value=runner.RenderedClaim(26)
                ),
                mock.patch.object(runner.common, "verify_catalogue_checkout"),
                mock.patch.object(
                    runner.common,
                    "validate_contract",
                    return_value=(suite, {}, inventory, [], root / "pack"),
                ),
                mock.patch.object(
                    runner.common,
                    "verify_materialisation",
                    side_effect=runner.common.RunnerError("tree SHA-256 mismatch"),
                ),
                mock.patch.object(runner.common, "inspect_codec_identity") as inspect,
                self.assertRaisesRegex(runner.common.RunnerError, "tree SHA-256 mismatch"),
            ):
                runner.execute(arguments)
            inspect.assert_not_called()


if __name__ == "__main__":
    unittest.main()
