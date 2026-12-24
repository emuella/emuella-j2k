#!/usr/bin/env python3
"""Measure the pinned extended codestreams against their references.

The suite's `extended_codestream_comparison` binds the ISO/IEC 15444-2
codestreams of ISO/IEC 15444-4:2024 Annex H to a PGX reference for each output
component. Annex H is informative and states no error bounds, so this runner
reports the peak absolute and the mean-squared error of every component and
nothing else: it has no limit to pass, and its results support no conformance
claim. A case that the codec refuses as unsupported is reported as refused.

Annex H states no order of the references either. Each case records how the
catalogue ordered its own, and the report repeats that. A case whose order was
inferred from decoded samples cannot show that a decoder puts its output
components in the right order.

The run exits 0 when every selected case was measured or refused, 1 when a
decode or comparison failed, and 2 when nothing could be run.
"""

from __future__ import annotations

import argparse
import dataclasses
import importlib.util
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
from typing import Any, Callable


sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
COMMON_SCRIPT = Path(__file__).with_name("run-layer2-conformance-inspection.py")
COMMON_SPEC = importlib.util.spec_from_file_location("layer2_inspection", COMMON_SCRIPT)
assert COMMON_SPEC is not None and COMMON_SPEC.loader is not None
common = importlib.util.module_from_spec(COMMON_SPEC)
sys.modules[COMMON_SPEC.name] = common
COMMON_SPEC.loader.exec_module(common)

PLAN_KEYS = {
    "pack_id",
    "standard",
    "clauses",
    "retrieval_commit",
    "normative_status",
    "stated_error_bounds",
    "stated_reference_order",
    "acceptance",
    "cases",
}
# What makes a result a measurement. A plan that says anything else needs
# another runner.
MEASURED_ONLY = {
    "normative_status": "informative",
    "stated_error_bounds": "none",
    "stated_reference_order": "none",
    "acceptance": "measured-only",
}
CASE_KEYS = {
    "id",
    "coding_extension",
    "input",
    "codestream_components",
    "reference_order",
    "references",
    "width",
    "height",
    "bits_per_sample",
    "signed",
}
CODING_EXTENSIONS = frozenset(
    {"multiple-component-transformation", "non-linear-transformation"}
)
REFERENCE_ORDERS = frozenset(
    {
        "file-number",
        "inferred-from-decoded-samples-by-component",
        "inferred-from-decoded-samples-by-component-triple",
    }
)
RESULT_KEYS = {
    "component",
    "route",
    "width",
    "height",
    "bits_per_sample",
    "signed",
    "samples",
    "peak_error",
    "mean_squared_error",
}
MAX_COMPONENTS = 16_384
MAX_EXTENT = 2**32 - 1
# The largest precision of the worker's PGX reader.
MAX_BITS_PER_SAMPLE = 32
REFUSAL = re.compile(r"refused=unsupported feature=([A-Za-z0-9]+)")
NAME = re.compile(r"[a-z0-9][a-z0-9/._-]*")


class RunnerError(Exception):
    """A plan or execution failure."""


@dataclasses.dataclass(frozen=True)
class ExtendedCase:
    id: str
    coding_extension: str
    input: str
    codestream_components: int
    # How the catalogue ordered the references; Annex H does not say.
    reference_order: str
    references: tuple[str, ...]
    # What every output component and its reference must have.
    width: int
    height: int
    bits_per_sample: int
    signed: bool


@dataclasses.dataclass(frozen=True)
class ComponentErrors:
    component: int
    route: str
    width: int
    height: int
    bits_per_sample: int
    signed: bool
    samples: int
    peak_error: int
    mean_squared_error: float


@dataclasses.dataclass(frozen=True)
class CaseOutcome:
    case: ExtendedCase
    # "measured", "refused" or "failed".
    outcome: str
    diagnostic: str = ""
    components: tuple[ComponentErrors, ...] = ()


@dataclasses.dataclass(frozen=True)
class Journey:
    """What `execute` does with the cases of one measured-only plan."""

    # The cases of the suite, given the inventory and the lock.
    load: Callable[[dict[str, Any], dict[str, Any], common.Lock], tuple[Any, ...]]
    # The outcome of a case, given the codec, the pack, the case, the timeout
    # and the most threads.
    measure: Callable[[Path, Path, Any, float, int | None], Any]
    show: Callable[[Any], None]
    # What the report says of all results.
    statements: tuple[str, ...]


def parse_args(what: str = "extended codestreams") -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=f"Verify and measure the pinned Annex H {what}."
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
        "--case",
        action="append",
        help="case ID to measure; repeat it for more (default: every case)",
    )
    parser.add_argument(
        "--max-threads",
        type=common.positive_thread_count,
        help="let each codec decode use up to this many threads",
    )
    parser.add_argument(
        "--lock", type=Path, default=ROOT / "testdata.lock.toml", help=argparse.SUPPRESS
    )
    parser.add_argument(
        "--timeout-seconds",
        type=common.positive_finite_seconds,
        default=120.0,
        help="limit for one case, whose components or pictures decode together",
    )
    arguments = parser.parse_args()
    if arguments.testdata is None:
        parser.error("--testdata or EMUELLA_TESTDATA_ROOT is required")
    return arguments


def exact_keys(record: object, expected: set[str], label: str) -> dict[str, Any]:
    if not isinstance(record, dict) or set(record) != expected:
        raise RunnerError(f"{label} is not a table of exactly its contracted fields")
    return record


def require_name(value: object, label: str) -> str:
    if not isinstance(value, str) or not NAME.fullmatch(value):
        raise RunnerError(f"{label} is not a plain name")
    return value


def inventory_file(value: object, suffix: str, paths: set[str], label: str) -> str:
    path = common.safe_relative_path(value, label)
    if PurePosixPath(path).suffix != suffix or path not in paths:
        raise RunnerError(f"{label} is not an inventory-backed {suffix} path")
    return path


def bounded_int(value: object, maximum: int, label: str) -> int:
    if type(value) is not int or not 1 <= value <= maximum:
        raise RunnerError(f"{label} is not an integer from 1 to {maximum}")
    return value


def load_extended_cases(
    suite: dict[str, Any], inventory: dict[str, Any], lock: common.Lock
) -> tuple[ExtendedCase, ...]:
    plan = exact_keys(
        suite.get("extended_codestream_comparison"),
        PLAN_KEYS,
        "extended-codestream plan",
    )
    if plan["pack_id"] != lock.pack_id:
        raise RunnerError("extended-codestream plan names another pack")
    for key, value in MEASURED_ONLY.items():
        if plan[key] != value:
            raise RunnerError(f"extended-codestream plan's {key} is not {value!r}")
    records = plan["cases"]
    if not isinstance(records, list) or not records:
        raise RunnerError("extended-codestream plan has no cases")
    paths = {asset["path"] for asset in inventory["assets"]}
    cases: list[ExtendedCase] = []
    bound: set[str] = set()
    for record in records:
        record = exact_keys(record, CASE_KEYS, "extended-codestream case")
        case_id = require_name(record["id"], "extended-codestream case ID")
        extension = record["coding_extension"]
        if not isinstance(extension, str) or extension not in CODING_EXTENSIONS:
            raise RunnerError(f"{case_id} exercises an unknown coding extension")
        reference_order = record["reference_order"]
        if not isinstance(reference_order, str) or reference_order not in REFERENCE_ORDERS:
            raise RunnerError(f"{case_id} names an unknown reference order")
        references = record["references"]
        if type(record["signed"]) is not bool:
            raise RunnerError(f"{case_id} signed is not a boolean")
        if not isinstance(references, list) or not 1 <= len(references) <= MAX_COMPONENTS:
            raise RunnerError(f"{case_id} has no usable list of references")
        case = ExtendedCase(
            case_id,
            extension,
            inventory_file(record["input"], ".j2k", paths, f"{case_id} input"),
            bounded_int(
                record["codestream_components"],
                MAX_COMPONENTS,
                f"{case_id} codestream_components",
            ),
            reference_order,
            tuple(
                inventory_file(reference, ".pgx", paths, f"{case_id} reference")
                for reference in references
            ),
            bounded_int(record["width"], MAX_EXTENT, f"{case_id} width"),
            bounded_int(record["height"], MAX_EXTENT, f"{case_id} height"),
            bounded_int(
                record["bits_per_sample"], MAX_BITS_PER_SAMPLE, f"{case_id} bits_per_sample"
            ),
            record["signed"],
        )
        files = {case.input, *case.references}
        if len(files) != 1 + len(case.references) or files & bound:
            raise RunnerError("extended-codestream plan binds a file twice")
        bound |= files
        cases.append(case)
    if len({case.id for case in cases}) != len(cases):
        raise RunnerError("extended-codestream plan repeats a case ID")
    return tuple(cases)


def select_cases(cases: tuple[Any, ...], identities: list[str] | None) -> tuple[Any, ...]:
    if identities is None:
        return cases
    unknown = sorted(set(identities) - {case.id for case in cases})
    if unknown:
        raise RunnerError(f"the plan has no case {', '.join(unknown)}")
    return tuple(case for case in cases if case.id in identities)


def component_errors(line: str, component: int, case: ExtendedCase) -> ComponentErrors:
    pairs = [token.partition("=")[::2] for token in line.split()]
    fields = dict(pairs)
    if len(fields) != len(pairs) or set(fields) != RESULT_KEYS:
        raise RunnerError("codec worker returned an unexpected measurement record")
    try:
        errors = ComponentErrors(
            component=int(fields["component"]),
            route=require_name(fields["route"], "decode route"),
            width=int(fields["width"]),
            height=int(fields["height"]),
            bits_per_sample=int(fields["bits_per_sample"]),
            signed={"true": True, "false": False}[fields["signed"]],
            samples=int(fields["samples"]),
            peak_error=int(fields["peak_error"]),
            mean_squared_error=float(fields["mean_squared_error"]),
        )
    except (ValueError, KeyError) as error:
        raise RunnerError("codec worker returned an invalid measurement") from error
    # A mean of squares lies between the peak's own share and its square.
    square = errors.peak_error**2
    if (
        errors.component != component
        or errors.samples < 1
        or errors.samples != errors.width * errors.height
        or not 1 <= errors.bits_per_sample <= MAX_BITS_PER_SAMPLE
        or not 0 <= errors.peak_error < 1 << errors.bits_per_sample
        or not math.isfinite(errors.mean_squared_error)
        or not square / errors.samples * (1 - 1e-12)
        <= errors.mean_squared_error
        <= square * (1 + 1e-12)
    ):
        raise RunnerError("codec worker returned an inconsistent measurement")
    for field in ("width", "height", "bits_per_sample", "signed"):
        measured, declared = getattr(errors, field), getattr(case, field)
        if measured != declared:
            raise RunnerError(
                f"component {component} has {field} {measured}, but the case declares {declared}"
            )
    return errors


def run_worker(
    command: list[str], pack_root: Path, timeout_seconds: float
) -> tuple[str, str, list[str]]:
    """Whether the codec worker measured, refused or failed, a diagnostic, and
    the records that it printed other than of a refusal. A failed worker's may
    be anything."""
    try:
        completed = subprocess.run(
            command, capture_output=True, text=True, timeout=timeout_seconds
        )
    except subprocess.TimeoutExpired:
        return "failed", "codec worker exceeded the timeout", []
    except OSError as error:
        raise RunnerError(f"cannot invoke codec worker: {error}") from error
    diagnostic = " ".join(completed.stderr.split()).replace(f"{pack_root}{os.sep}", "")
    lines = completed.stdout.splitlines()
    refusal = REFUSAL.fullmatch(lines[-1]) if lines else None
    if refusal is not None and completed.returncode == 2:
        return "refused", f"{refusal[1]}: {diagnostic}", lines[:-1]
    if completed.returncode != 0:
        status = (
            f"signal {-completed.returncode}"
            if completed.returncode < 0
            else f"exit {completed.returncode}"
        )
        return "failed", f"{status}: {diagnostic}", lines
    return "measured", "", lines


def measure_case(
    codec: Path,
    pack_root: Path,
    case: ExtendedCase,
    timeout_seconds: float,
    max_threads: int | None = None,
) -> CaseOutcome:
    """Decode a case once and measure every component of the result."""
    command = [
        str(codec),
        "measure-pgx",
        *(["--max-threads", str(max_threads)] if max_threads is not None else []),
        str(pack_root / case.input),
        *(str(pack_root / reference) for reference in case.references),
    ]
    outcome, diagnostic, lines = run_worker(command, pack_root, timeout_seconds)
    if outcome == "failed":
        return CaseOutcome(case, outcome, diagnostic, ())
    try:
        if len(lines) != (len(case.references) if outcome == "measured" else 0):
            raise RunnerError("codec worker did not measure one component for each reference")
        components = tuple(
            component_errors(line, component, case) for component, line in enumerate(lines)
        )
    except RunnerError as error:
        # The cases already measured keep their results.
        return CaseOutcome(case, "failed", str(error))
    return CaseOutcome(case, outcome, diagnostic, components)


def print_outcome(outcome: CaseOutcome) -> None:
    case = outcome.case
    print(
        f"case={case.id} coding_extension={case.coding_extension} input={case.input} "
        f"declared_codestream_components={case.codestream_components} "
        f"output_components={len(case.references)} "
        f"reference_order={case.reference_order} outcome={outcome.outcome}"
        + (
            f" diagnostic={json.dumps(outcome.diagnostic, ensure_ascii=True)}"
            if outcome.diagnostic
            else ""
        )
    )
    for errors, reference in zip(outcome.components, case.references, strict=False):
        print(
            f"case={case.id} component={errors.component} reference={reference} "
            f"route={errors.route} width={errors.width} height={errors.height} "
            f"bits_per_sample={errors.bits_per_sample} "
            f"signed={str(errors.signed).lower()} samples={errors.samples} "
            f"peak_error={errors.peak_error} "
            f"mean_squared_error={errors.mean_squared_error:.17g}"
        )


def extended_codestreams() -> Journey:
    return Journey(
        load_extended_cases,
        measure_case,
        print_outcome,
        (
            "measured only: Annex H states no error bounds, so no result is a pass",
            "Annex H states no reference order: a case whose order was inferred from "
            "decoded samples cannot show that output components are in the right order",
        ),
    )


def execute(arguments: argparse.Namespace, journey: Journey | None = None) -> int:
    journey = journey or extended_codestreams()
    lock = common.load_lock(arguments.lock.resolve())
    testdata_root = arguments.testdata.resolve()
    common.verify_catalogue_checkout(testdata_root, lock)
    suite, pack, inventory, _, default_root = common.validate_contract(testdata_root, lock)
    cases = select_cases(journey.load(suite, inventory, lock), arguments.case)
    pack_root = (arguments.pack_root or default_root).resolve()
    asset_count, byte_count = common.verify_materialisation(pack_root, pack, inventory, lock)
    codec_identity = common.inspect_codec_identity(arguments.codec, False)
    print(
        f"verified catalogue {lock.catalogue_commit}; suite {lock.suite_id} "
        f"r{lock.suite_revision}; pack {lock.pack_id}@{lock.pack_version}"
    )
    print(
        f"verified archive SHA-256 {lock.archive_sha256}; {asset_count} assets "
        f"({byte_count} bytes); tree SHA-256 {lock.tree_sha256}"
    )
    for statement in journey.statements:
        print(statement)
    outcomes: list[Any] = []
    with common.snapshot_codec(codec_identity) as codec_snapshot:
        common.print_codec_identity(codec_identity, codec_snapshot)
        for case in cases:
            outcomes.append(
                journey.measure(
                    codec_snapshot.path,
                    pack_root,
                    case,
                    arguments.timeout_seconds,
                    arguments.max_threads,
                )
            )
    common.verify_codec_identity_unchanged(codec_identity)
    for outcome in outcomes:
        journey.show(outcome)
    counts = {
        name: sum(outcome.outcome == name for outcome in outcomes)
        for name in ("measured", "refused", "failed")
    }
    print(" ".join(f"{name}={count}" for name, count in counts.items()))
    return 1 if counts["failed"] else 0


def main() -> int:
    try:
        return execute(parse_args())
    except (RunnerError, common.RunnerError) as error:
        print(f"layer2-extended-codestreams: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
