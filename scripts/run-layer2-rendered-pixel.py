#!/usr/bin/env python3
"""Run the pinned full-frame rendered-pixel comparisons.

The plan's JP2 `cases` and its JPH `jph_cases` both run. A JPH case selects the
variant with the greatest `B_MAGB` that does not exceed the decoder's declared
`M_MAGB`; a case with no such variant is not applicable. A JPH case with a
`component` compares one reconstructed image component with an 8-bit PGM and
no colour conversion. Cases the lock records as blocked must be refused by the
codec with a typed colour-model refusal; the runner reports them as blocked,
not as failures, and treats any other outcome for them as an error.
"""

from __future__ import annotations

import argparse
import dataclasses
import importlib.util
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
from typing import Any


sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
COMMON_SCRIPT = Path(__file__).with_name("run-layer2-conformance-inspection.py")
COMMON_SPEC = importlib.util.spec_from_file_location("layer2_inspection", COMMON_SCRIPT)
assert COMMON_SPEC is not None and COMMON_SPEC.loader is not None
common = importlib.util.module_from_spec(COMMON_SPEC)
sys.modules[COMMON_SPEC.name] = common
COMMON_SPEC.loader.exec_module(common)
CANARY_SCRIPT = Path(__file__).with_name("run-layer2-decoded-pixel-canary.py")
CANARY_SPEC = importlib.util.spec_from_file_location("layer2_canary", CANARY_SCRIPT)
assert CANARY_SPEC is not None and CANARY_SPEC.loader is not None
canary = importlib.util.module_from_spec(CANARY_SPEC)
sys.modules[CANARY_SPEC.name] = canary
CANARY_SPEC.loader.exec_module(canary)

PLAN_KEYS = {"pack_id", "standard", "clauses", "retrieval_commit", "cases"}
OPTIONAL_PLAN_KEYS = {"jph_cases"}
CASE_KEYS = {
    "id",
    "input",
    "reference",
    "width",
    "height",
    "components",
    "bits_per_sample",
    "rendered_colour_space",
    "reference_layout",
    "peak_error_limit",
}
JPH_CASE_KEYS = (CASE_KEYS - {"input"}) | {"variants"}
OPTIONAL_JPH_CASE_KEYS = {"component"}
VARIANT_KEYS = {"input", "b_magb"}
EXPECTED_RESULT_KEYS = {
    "components",
    "route",
    "width",
    "height",
    "samples",
    "peak",
    "limit",
    "passed",
}
EXPECTED_COMPONENT_RESULT_KEYS = (EXPECTED_RESULT_KEYS - {"components"}) | {"component"}
CLAIM_KEYS = {"restricted_icc_cases"}
BLOCKED_REASON = "restricted-icc"
EXPECTED_REFUSAL = "refused=unsupported feature=ColorModel"
MAX_MAGNITUDE_BITS = 255
MAX_COMPONENT_INDEX = 16383
MAX_COMPARISON_SAMPLES = 100_000_000
REPORT_SAFE_CASE_ID = re.compile(
    r"[a-z0-9](?:[a-z0-9./-]*[a-z0-9.-])?", re.ASCII
)


class RunnerError(Exception):
    """A rendered-pixel contract or execution failure."""


@dataclasses.dataclass(frozen=True)
class RenderedCase:
    id: str
    input: str
    reference: str
    width: int
    height: int
    components: int
    peak_error_limit: int
    # The selected JPH variant's B_MAGB; None for a JP2 case.
    b_magb: int | None = None
    # The reconstructed image component a JPH component case compares with
    # its PGM reference; None for a rendered sRGB case.
    component: int | None = None


@dataclasses.dataclass(frozen=True)
class RenderedPlan:
    cases: tuple[RenderedCase, ...]
    # JPH case IDs that have no variant within the declared M_MAGB.
    not_applicable: tuple[str, ...] = ()


@dataclasses.dataclass(frozen=True)
class RenderedClaim:
    m_magb: int
    blocked: frozenset[str] = frozenset()


@dataclasses.dataclass(frozen=True)
class RenderedResult:
    components: int
    route: str
    width: int
    height: int
    samples: int
    peak: int
    limit: int
    passed: bool


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify and run the pinned Layer 2 rendered-pixel comparisons."
    )
    parser.add_argument(
        "--testdata",
        type=Path,
        default=os.environ.get("EMUELLA_TESTDATA_ROOT"),
        help="emuella-testdata checkout (or set EMUELLA_TESTDATA_ROOT)",
    )
    parser.add_argument("--pack-root", type=Path, help="explicit materialised pack root")
    parser.add_argument(
        "--codec",
        type=Path,
        default=common.canonical_codec_path(),
        help="emuella-j2k executable built from this checkout",
    )
    parser.add_argument(
        "--unbound-codec",
        action="store_true",
        help="allow an arbitrary executable as diagnostic, non-qualification evidence",
    )
    parser.add_argument("--case", help="run only this rendered case ID")
    parser.add_argument(
        "--m-magb",
        type=int,
        help=(
            "declared M_MAGB for JPH variant selection; defaults to the lowest "
            "magnitude claim in the lock's decoded-pixel qualification"
        ),
    )
    parser.add_argument(
        "--general-only",
        action="store_true",
        help=(
            "render every case through the general presentation alone, failing "
            "where it refuses rather than falling back to another route"
        ),
    )
    parser.add_argument(
        "--max-threads",
        type=common.positive_thread_count,
        help=(
            "let each codec decode use up to this many threads, counting the "
            "calling thread; output must equal a decode on one thread"
        ),
    )
    parser.add_argument(
        "--lock", type=Path, default=ROOT / "testdata.lock.toml", help=argparse.SUPPRESS
    )
    parser.add_argument(
        "--timeout-seconds", type=common.positive_finite_seconds, default=10.0
    )
    arguments = parser.parse_args()
    if arguments.testdata is None:
        parser.error("--testdata or EMUELLA_TESTDATA_ROOT is required")
    return arguments


def positive_int(value: object, label: str, maximum: int) -> int:
    if (
        not isinstance(value, int)
        or isinstance(value, bool)
        or value <= 0
        or value > maximum
    ):
        raise RunnerError(f"{label} is outside its supported integer range")
    return value


def non_negative_int(value: object, label: str, maximum: int) -> int:
    if (
        not isinstance(value, int)
        or isinstance(value, bool)
        or value < 0
        or value > maximum
    ):
        raise RunnerError(f"{label} is outside its supported integer range")
    return value


def inventory_paths(inventory: dict[str, Any]) -> set[str]:
    assets = inventory.get("assets")
    if not isinstance(assets, list):
        raise RunnerError("locked inventory lacks assets")
    paths: set[str] = set()
    for asset in assets:
        if not isinstance(asset, dict):
            raise RunnerError("locked inventory contains a non-table asset")
        path = common.safe_relative_path(asset.get("path"), "inventory asset path")
        if path in paths:
            raise RunnerError("locked inventory repeats an asset path")
        paths.add(path)
    return paths


def report_safe_case_id(value: object) -> str:
    if (
        not isinstance(value, str)
        or REPORT_SAFE_CASE_ID.fullmatch(value) is None
        or ".." in PurePosixPath(value).parts
    ):
        raise RunnerError("rendered-pixel case ID is not a report-safe catalogue ID")
    return value


def load_claim(path: Path, m_magb: int | None) -> RenderedClaim:
    data = common.load_toml(path)
    decoded = data.get("decoded_pixel_qualification")
    if not isinstance(decoded, dict):
        raise RunnerError("lock lacks the decoded-pixel qualification claim")
    claims = [
        positive_int(decoded.get(key), f"lock {key} claim", MAX_MAGNITUDE_BITS)
        for key in ("m_magb", "htirv_m_magb")
    ]
    if m_magb is None:
        # A JPH variant may be reversible or irreversible, so only the lower
        # claim holds for every variant.
        m_magb = min(claims)
    else:
        m_magb = positive_int(m_magb, "declared M_MAGB", min(claims))
    rendered = data.get("rendered_pixel_qualification")
    if not isinstance(rendered, dict) or set(rendered) != CLAIM_KEYS:
        raise RunnerError("lock lacks the exact rendered-pixel qualification claim")
    blocked = rendered["restricted_icc_cases"]
    if not isinstance(blocked, list) or len(set(blocked)) != len(blocked):
        raise RunnerError("restricted-ICC claim is not a unique case list")
    return RenderedClaim(
        m_magb=m_magb,
        blocked=frozenset(report_safe_case_id(case_id) for case_id in blocked),
    )


def plan_header(
    suite: dict[str, Any], lock: common.Lock
) -> tuple[list[object], list[object] | None]:
    plan = suite.get("rendered_pixel_comparison")
    if not isinstance(plan, dict) or not PLAN_KEYS <= set(plan) <= PLAN_KEYS | OPTIONAL_PLAN_KEYS:
        raise RunnerError("suite lacks the exact rendered-pixel plan shape")
    if plan.get("pack_id") != lock.pack_id:
        raise RunnerError("rendered-pixel plan does not name the locked pack")
    if not isinstance(plan.get("standard"), str) or not plan["standard"]:
        raise RunnerError("rendered-pixel plan lacks its standards authority")
    clauses = plan.get("clauses")
    if (
        not isinstance(clauses, list)
        or not clauses
        or len(set(clauses)) != len(clauses)
        or any(not isinstance(clause, str) or not clause for clause in clauses)
    ):
        raise RunnerError("rendered-pixel plan lacks unique clause authority")
    retrieval = plan.get("retrieval_commit")
    if (
        not isinstance(retrieval, str)
        or len(retrieval) != 40
        or any(character not in "0123456789abcdef" for character in retrieval)
    ):
        raise RunnerError("rendered-pixel plan has an invalid retrieval revision")
    records = plan.get("cases")
    if not isinstance(records, list) or not records:
        raise RunnerError("rendered-pixel plan has no cases")
    jph_records = plan.get("jph_cases")
    if jph_records is not None and (not isinstance(jph_records, list) or not jph_records):
        raise RunnerError("rendered-pixel plan has an empty JPH case list")
    return records, jph_records


def checked_shape(
    record: dict[str, Any], *, component: bool
) -> tuple[int, int, int, int]:
    """Returns the width, height, component count and limit of one case."""

    if component:
        if (
            record.get("components") != 1
            or record.get("bits_per_sample") != 8
            or record.get("rendered_colour_space") != "none"
            or record.get("reference_layout") != "pgm-grey-u8"
        ):
            raise RunnerError("component case is outside the PGM-grey-u8 boundary")
    elif (
        record.get("components") != 3
        or record.get("bits_per_sample") != 8
        or record.get("rendered_colour_space") != "sRGB"
        or record.get("reference_layout") != "tiff-rgb-u8-contiguous"
    ):
        raise RunnerError("rendered case is outside the RGB-u8-contiguous boundary")
    width = positive_int(record.get("width"), "rendered width", 0xFFFF_FFFF)
    height = positive_int(record.get("height"), "rendered height", 0xFFFF_FFFF)
    components = positive_int(record.get("components"), "rendered components", 3)
    if width * height * components > MAX_COMPARISON_SAMPLES:
        raise RunnerError("rendered sample count exceeds the worker bound")
    limit = non_negative_int(
        record.get("peak_error_limit"), "rendered peak-error limit", 255
    )
    return width, height, components, limit


def checked_path(value: object, label: str, suffix: str, paths: set[str]) -> str:
    path = common.safe_relative_path(value, label)
    if PurePosixPath(path).suffix != suffix:
        raise RunnerError(f"{label} is not a {suffix} file")
    if path not in paths:
        raise RunnerError(f"{label} is absent from the locked inventory")
    return path


def select_variant(
    variants: object, m_magb: int, paths: set[str]
) -> tuple[str, int] | None:
    """Returns the variant with the greatest B_MAGB not above M_MAGB."""

    if not isinstance(variants, list) or not variants:
        raise RunnerError("JPH case lacks variants")
    selected: tuple[str, int] | None = None
    previous = -1
    inputs: set[str] = set()
    for variant in variants:
        if not isinstance(variant, dict) or set(variant) != VARIANT_KEYS:
            raise RunnerError("JPH variant has an unexpected schema shape")
        b_magb = non_negative_int(variant.get("b_magb"), "JPH B_MAGB", MAX_MAGNITUDE_BITS)
        if b_magb <= previous:
            raise RunnerError("JPH variants are not in strictly increasing B_MAGB order")
        previous = b_magb
        input_path = checked_path(variant.get("input"), "JPH input", ".jph", paths)
        if input_path in inputs:
            raise RunnerError("JPH case repeats a variant input")
        inputs.add(input_path)
        if b_magb <= m_magb:
            selected = (input_path, b_magb)
    return selected


def load_rendered_cases(
    suite: dict[str, Any],
    inventory: dict[str, Any],
    lock: common.Lock,
    m_magb: int = MAX_MAGNITUDE_BITS,
) -> RenderedPlan:
    records, jph_records = plan_header(suite, lock)
    paths = inventory_paths(inventory)
    cases: list[RenderedCase] = []
    not_applicable: list[str] = []
    case_ids: set[str] = set()
    input_paths: set[str] = set()
    reference_paths: set[str] = set()

    def new_case_id(record: dict[str, Any]) -> str:
        case_id = report_safe_case_id(record.get("id"))
        if case_id in case_ids:
            raise RunnerError("rendered-pixel case ID is repeated")
        case_ids.add(case_id)
        return case_id

    for record in records:
        if not isinstance(record, dict) or set(record) != CASE_KEYS:
            raise RunnerError("rendered-pixel case has an unexpected schema shape")
        case_id = new_case_id(record)
        input_path = checked_path(record.get("input"), "rendered input", ".jp2", paths)
        reference_path = checked_path(
            record.get("reference"), "rendered reference", ".tif", paths
        )
        if input_path in input_paths or reference_path in reference_paths:
            raise RunnerError("rendered plan repeats an input or reference path")
        input_paths.add(input_path)
        reference_paths.add(reference_path)
        width, height, components, limit = checked_shape(record, component=False)
        cases.append(
            RenderedCase(case_id, input_path, reference_path, width, height, components, limit)
        )

    # JPH files 1 to 9 reuse the JP2 references and every component case of
    # one file shares that file's variants, so JPH references are unique only
    # among JPH cases, and each selected input component is compared once.
    jph_references: set[str] = set()
    jph_components: set[tuple[str, int]] = set()
    for record in jph_records or []:
        if not isinstance(record, dict) or not (
            JPH_CASE_KEYS <= set(record) <= JPH_CASE_KEYS | OPTIONAL_JPH_CASE_KEYS
        ):
            raise RunnerError("JPH case has an unexpected schema shape")
        case_id = new_case_id(record)
        component = record.get("component")
        if component is not None:
            component = non_negative_int(component, "JPH component", MAX_COMPONENT_INDEX)
        reference_path = checked_path(
            record.get("reference"),
            "JPH reference",
            ".tif" if component is None else ".pgm",
            paths,
        )
        width, height, components, limit = checked_shape(
            record, component=component is not None
        )
        selected = select_variant(record.get("variants"), m_magb, paths)
        if reference_path in jph_references:
            raise RunnerError("JPH plan repeats a reference")
        jph_references.add(reference_path)
        if selected is None:
            not_applicable.append(case_id)
            continue
        input_path, b_magb = selected
        if component is not None:
            if (input_path, component) in jph_components:
                raise RunnerError("JPH plan repeats a component case")
            jph_components.add((input_path, component))
        cases.append(
            RenderedCase(
                case_id,
                input_path,
                reference_path,
                width,
                height,
                components,
                limit,
                b_magb=b_magb,
                component=component,
            )
        )
    return RenderedPlan(tuple(cases), tuple(not_applicable))


def resolve_inventory_path(pack_root: Path, path: str, label: str) -> Path:
    try:
        resolved = (pack_root / path).resolve(strict=True)
        resolved.relative_to(pack_root)
    except (OSError, ValueError) as error:
        raise RunnerError(f"{label} does not resolve inside the verified pack") from error
    if not resolved.is_file() or resolved.is_symlink():
        raise RunnerError(f"{label} is not a verified regular file")
    return resolved


def parse_worker_output(
    output: str, case: RenderedCase, *, general_only: bool = False
) -> RenderedResult:
    fields: dict[str, str] = {}
    for token in output.strip().split():
        key, separator, value = token.partition("=")
        if not separator or not key or not value or key in fields:
            raise RunnerError("codec worker returned a malformed aggregate record")
        fields[key] = value
    component_case = case.component is not None
    expected = EXPECTED_COMPONENT_RESULT_KEYS if component_case else EXPECTED_RESULT_KEYS
    if set(fields) != expected:
        raise RunnerError("codec worker returned an unexpected aggregate record")
    if component_case and fields["component"] != str(case.component):
        raise RunnerError("codec worker compared a different component")
    try:
        result = RenderedResult(
            components=1 if component_case else int(fields["components"]),
            route=fields["route"],
            width=int(fields["width"]),
            height=int(fields["height"]),
            samples=int(fields["samples"]),
            peak=int(fields["peak"]),
            limit=int(fields["limit"]),
            passed={"true": True, "false": False}[fields["passed"]],
        )
    except (ValueError, KeyError) as error:
        raise RunnerError("codec worker returned invalid aggregate values") from error
    if (
        result.components != case.components
        or result.width != case.width
        or result.height != case.height
        or result.samples != case.width * case.height * case.components
        or result.peak < 0
        or result.peak > 255
        or result.limit != case.peak_error_limit
    ):
        raise RunnerError("codec worker aggregates disagree with the rendered contract")
    if result.passed != (result.peak <= result.limit):
        raise RunnerError("codec worker pass state disagrees with its aggregates")
    if result.route not in canary.DECODE_ROUTES:
        raise RunnerError("codec worker named an unknown decode route")
    if general_only and result.route != canary.GENERAL_ROUTE:
        raise RunnerError(
            "codec worker did not render a general-only case through the general "
            "presentation"
        )
    return result


def run_case(
    codec: Path,
    input_path: Path,
    reference_path: Path,
    case: RenderedCase,
    timeout_seconds: float,
    blocked: bool = False,
    *,
    general_only: bool = False,
    max_threads: int | None = None,
) -> RenderedResult | None:
    """Runs one case; returns None for a blocked case the codec refused."""

    shape = [
        "--width",
        str(case.width),
        "--height",
        str(case.height),
    ]
    if case.component is None:
        command = [
            str(codec),
            "compare-rendered-tiff-rgb",
            str(input_path),
            str(reference_path),
            *shape,
            "--components",
            str(case.components),
        ]
    else:
        command = [
            str(codec),
            "compare-component-pgm",
            str(input_path),
            str(reference_path),
            "--component",
            str(case.component),
            *shape,
        ]
    command += ["--peak-error-limit", str(case.peak_error_limit)]
    if general_only:
        command.append("--general-only")
    if max_threads is not None:
        command += ["--max-threads", str(max_threads)]
    try:
        completed = subprocess.run(
            command, capture_output=True, text=True, timeout=timeout_seconds
        )
    except subprocess.TimeoutExpired as error:
        raise RunnerError("codec worker exceeded the finite timeout") from error
    except OSError as error:
        raise RunnerError("cannot invoke codec worker") from error
    if not completed.stdout.strip():
        outcome = (
            f"signal {-completed.returncode}"
            if completed.returncode < 0
            else f"exit {completed.returncode}"
        )
        diagnostic = " ".join(completed.stderr.strip().split())
        for protected_path in (input_path, reference_path):
            diagnostic = diagnostic.replace(str(protected_path), "<asset>")
        detail = f": {diagnostic}" if diagnostic else ""
        raise RunnerError(f"codec worker produced no aggregate record ({outcome}){detail}")
    refusal = completed.stdout.strip()
    if refusal.startswith("refused="):
        if blocked and refusal == EXPECTED_REFUSAL and completed.returncode == 2:
            return None
        detail = " ".join(refusal.split()[:2])
        raise RunnerError(f"codec worker refused a case the lock does not block ({detail})")
    if blocked:
        raise RunnerError("codec worker did not refuse a case the lock blocks")
    result = parse_worker_output(completed.stdout, case, general_only=general_only)
    if completed.returncode == 0 and result.passed and not completed.stderr.strip():
        return result
    if completed.returncode == 2 and not result.passed:
        return result
    raise RunnerError("codec worker exit state disagrees with its aggregate record")


def execute(arguments: argparse.Namespace) -> int:
    lock = common.load_lock(arguments.lock.resolve())
    testdata_root = arguments.testdata.resolve()
    common.verify_catalogue_checkout(testdata_root, lock)
    suite, pack, inventory, _, default_root = common.validate_contract(testdata_root, lock)
    claim = load_claim(arguments.lock.resolve(), arguments.m_magb)
    plan = load_rendered_cases(suite, inventory, lock, claim.m_magb)
    # Every JPH case is either selected or not applicable, so this is the
    # plan's whole case-ID set.
    if not claim.blocked <= {case.id for case in plan.cases} | set(plan.not_applicable):
        raise RunnerError("lock blocks a case the rendered-pixel plan does not contain")
    cases = plan.cases
    not_applicable = plan.not_applicable
    if arguments.case is not None:
        cases = tuple(case for case in cases if case.id == arguments.case)
        not_applicable = tuple(
            case_id for case_id in not_applicable if case_id == arguments.case
        )
        if not cases and not not_applicable:
            raise RunnerError("rendered-pixel plan has no such case")
    pack_root = (arguments.pack_root or default_root).resolve()
    asset_count, byte_count = common.verify_materialisation(pack_root, pack, inventory, lock)
    resolved_cases = [
        (
            case,
            resolve_inventory_path(pack_root, case.input, "rendered input"),
            resolve_inventory_path(pack_root, case.reference, "rendered reference"),
        )
        for case in cases
    ]
    codec_identity = common.inspect_codec_identity(arguments.codec, arguments.unbound_codec)
    print(
        f"verified catalogue {lock.catalogue_commit}; suite {lock.suite_id} "
        f"r{lock.suite_revision}; pack {lock.pack_id}@{lock.pack_version}"
    )
    print(
        f"verified archive SHA-256 {lock.archive_sha256}; {asset_count} assets "
        f"({byte_count} bytes); tree SHA-256 {lock.tree_sha256}"
    )
    results: list[tuple[RenderedCase, RenderedResult | None]] = []
    with common.snapshot_codec(codec_identity) as codec_snapshot:
        common.print_codec_identity(codec_identity, codec_snapshot)
        for case, input_path, reference_path in resolved_cases:
            results.append(
                (
                    case,
                    run_case(
                        codec_snapshot.path,
                        input_path,
                        reference_path,
                        case,
                        arguments.timeout_seconds,
                        case.id in claim.blocked,
                        general_only=arguments.general_only,
                        max_threads=arguments.max_threads,
                    ),
                )
            )
    common.verify_codec_identity_unchanged(codec_identity)
    passed = failed = blocked = 0
    identity = f"pack={lock.pack_id}@{lock.pack_version}"
    for case, result in results:
        variant = "" if case.b_magb is None else f" b_magb={case.b_magb}"
        if result is None:
            blocked += 1
            print(f"{identity} case={case.id}{variant} status=blocked reason={BLOCKED_REASON}")
            continue
        passed += result.passed
        failed += not result.passed
        channels = (
            f"components={result.components}"
            if case.component is None
            else f"component={case.component}"
        )
        print(
            f"{identity} case={case.id}{variant} "
            f"{channels} route={result.route} width={result.width} height={result.height} "
            f"samples={result.samples} peak={result.peak} limit={result.limit} "
            f"passed={str(result.passed).lower()}"
        )
    for case_id in not_applicable:
        print(f"{identity} case={case_id} status=not-applicable m_magb={claim.m_magb}")
    print(
        f"summary m_magb={claim.m_magb} cases={len(results)} passed={passed} "
        f"failed={failed} blocked={blocked} not_applicable={len(not_applicable)}"
    )
    return 1 if failed else 0


def main() -> int:
    try:
        return execute(parse_args())
    except (RunnerError, common.RunnerError) as error:
        print(f"layer2-rendered-pixel: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
