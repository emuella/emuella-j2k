#!/usr/bin/env python3
"""Qualify a pinned catalogue-derived decoded-pixel set.

The lock claims M_MAGB separately for irreversible HT (HTIRV) codestreams and
for reversible ones (ISO/IEC 15444-4 6.4). Each variant's CAP marker states
whether it may be HTIRV and its B_MAGB (ISO/IEC 15444-15 A.3.7); the runner
requires that B_MAGB to equal the catalogue's and selects, per case, the
greatest B_MAGB not exceeding the claim that applies to its variant.
"""

from __future__ import annotations

import argparse
from collections.abc import Callable
import dataclasses
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import sys
from typing import Any


sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
CANARY_SCRIPT = Path(__file__).with_name("run-layer2-decoded-pixel-canary.py")
CANARY_SPEC = importlib.util.spec_from_file_location("layer2_canary", CANARY_SCRIPT)
assert CANARY_SPEC is not None and CANARY_SPEC.loader is not None
canary = importlib.util.module_from_spec(CANARY_SPEC)
sys.modules[CANARY_SPEC.name] = canary
CANARY_SPEC.loader.exec_module(canary)
common = canary.common

DERIVED_SETS = ("DS0", "DS1")
DEFAULT_SELECTION = ("DS0", 0, "0")
SELECTION_RULE = "greatest-b-magb-not-exceeding-m-magb"
CODING_MODES = frozenset({"HTONLY", "HTMIX"})
EXPECTED_NORMALISATION = {
    "order_dependent": [
        "resolution-reduction",
        "recover-first-codestream-component",
        "round-to-nearest-integer",
        "clip-to-declared-sample-range",
        "reference-bit-depth-arithmetic-shift",
        "reference-grid-subsampling",
        "upper-left-reference-crop",
    ],
    "order_independent": [
        "planar-component-deinterleave",
        "big-endian-byte-order",
        "sign-extend-to-byte-boundary",
    ],
}


class RunnerError(Exception):
    """A capability, derived-set contract, or execution failure."""


@dataclasses.dataclass(frozen=True)
class DerivedSetClaim:
    id: str
    profile: int
    compliance_class: str


@dataclasses.dataclass(frozen=True)
class Capability:
    derived_sets: tuple[DerivedSetClaim, ...]
    magnitude: canary.MagnitudeClaims
    supported_coding_modes: frozenset[str]
    unsupported_coding_modes: frozenset[str]


@dataclasses.dataclass(frozen=True)
class DerivedCase:
    id: str
    coding_mode: str
    input: str | None
    b_magb: int | None
    comparison: canary.ComparisonSelection | None
    htirv: bool | None = None


@dataclasses.dataclass(frozen=True)
class CaseOutcome:
    case: DerivedCase
    outcome: str
    diagnostic: str
    aggregates: tuple[tuple[str, canary.ComparisonResult], ...] = ()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify and run the pinned Layer 2 decoded-pixel derived set."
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
        "--derived-set",
        choices=DERIVED_SETS,
        help=f"claimed derived set to run (default {DEFAULT_SELECTION[0]})",
    )
    parser.add_argument(
        "--profile", type=int, choices=(0, 1), help="profile of the derived set"
    )
    parser.add_argument(
        "--compliance-class",
        choices=("0", "1"),
        help="Part 4 compliance class of the derived set",
    )
    parser.add_argument(
        "--report-all",
        action="store_true",
        help="report deliberately unsupported coding modes without executing them",
    )
    parser.add_argument(
        "--caller-owned-output",
        action="store_true",
        help=(
            "decode output-window and reduced comparisons into caller-owned planes "
            "with decode_partial_into, requiring them to equal decode_partial"
        ),
    )
    parser.add_argument(
        "--general-only",
        action="store_true",
        help=(
            "decode every comparison through the general Part 1 path alone, "
            "failing where it refuses rather than falling back to another route"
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
    if arguments.general_only and arguments.caller_owned_output:
        parser.error("--general-only cannot be combined with --caller-owned-output")
    selectors = (arguments.derived_set, arguments.profile, arguments.compliance_class)
    if all(selector is None for selector in selectors):
        selectors = DEFAULT_SELECTION
    elif any(selector is None for selector in selectors):
        parser.error("--derived-set, --profile and --compliance-class select together")
    arguments.selection = DerivedSetClaim(*selectors)
    return arguments


def exact_keys(record: dict[str, Any], expected: set[str], label: str) -> None:
    if set(record) != expected:
        missing = sorted(expected - set(record))
        extra = sorted(set(record) - expected)
        raise RunnerError(f"{label} fields disagree: missing={missing!r} extra={extra!r}")


def bounded_int(value: object, label: str, maximum: int) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not 0 <= value <= maximum:
        raise RunnerError(f"{label} is outside its supported integer range")
    return value


def unique_modes(value: object, label: str) -> frozenset[str]:
    if (
        not isinstance(value, list)
        or any(not isinstance(mode, str) or mode not in CODING_MODES for mode in value)
        or len(value) != len(set(value))
    ):
        raise RunnerError(f"{label} is duplicated or unsupported")
    return frozenset(value)


def parse_derived_set_claims(value: object) -> tuple[DerivedSetClaim, ...]:
    if not isinstance(value, list) or not value:
        raise RunnerError("derived-set claims are absent")
    claims: list[DerivedSetClaim] = []
    for record in value:
        if not isinstance(record, dict):
            raise RunnerError("derived-set claim is not a table")
        exact_keys(record, {"id", "profile", "compliance_class"}, "derived-set claim")
        compliance_class = record["compliance_class"]
        if record["id"] not in DERIVED_SETS or compliance_class not in ("0", "1"):
            raise RunnerError("derived-set claim names an unknown set or class")
        claims.append(
            DerivedSetClaim(
                record["id"],
                bounded_int(record["profile"], "derived-set profile claim", 1),
                compliance_class,
            )
        )
    if len(claims) != len(set(claims)):
        raise RunnerError("derived-set claims repeat a set")
    # DS0 is a subset of DS1 (ISO/IEC 15444-4 6.1), so a DS1 claim of one class
    # entails the DS0 claim of that class.
    classes_with_ds0 = {claim.compliance_class for claim in claims if claim.id == "DS0"}
    if any(claim.id == "DS1" and claim.compliance_class not in classes_with_ds0 for claim in claims):
        raise RunnerError("a DS1 claim requires the DS0 claim of its class")
    # Compliance-class guarantees increase with the class (ISO/IEC 15444-4
    # 6.1), so a Class 1 claim of a set and profile entails the Class 0 claim
    # of that set and profile.
    held = {(claim.id, claim.profile, claim.compliance_class) for claim in claims}
    if any(
        claim.compliance_class == "1" and (claim.id, claim.profile, "0") not in held
        for claim in claims
    ):
        raise RunnerError("a Class 1 claim requires the Class 0 claim of its set and profile")
    return tuple(claims)


def load_capability(path: Path) -> tuple[common.Lock, Capability]:
    lock = common.load_lock(path)
    data = common.load_toml(path)
    claim = data.get("decoded_pixel_qualification")
    if not isinstance(claim, dict):
        raise RunnerError("lock lacks the decoded-pixel qualification claim")
    expected = {
        "derived_sets",
        "m_magb",
        "htirv_m_magb",
        "supported_coding_modes",
        "unsupported_coding_modes",
    }
    exact_keys(claim, expected, "decoded-pixel qualification claim")
    supported = unique_modes(claim["supported_coding_modes"], "supported coding-mode claim")
    unsupported = unique_modes(
        claim["unsupported_coding_modes"], "unsupported coding-mode claim"
    )
    if supported & unsupported or supported | unsupported != CODING_MODES:
        raise RunnerError("supported and unsupported coding-mode claims must partition the modes")
    # Each HT set is a subset of its HM set (ISO/IEC 15444-4 6.1), so a
    # mixed-mode claim entails the HT-only claim.
    if "HTONLY" not in supported:
        raise RunnerError("a coding-mode claim must include HTONLY")
    try:
        magnitude = canary.parse_magnitude_claims(claim)
    except canary.RunnerError as error:
        raise RunnerError(str(error)) from error
    capability = Capability(
        derived_sets=parse_derived_set_claims(claim["derived_sets"]),
        magnitude=magnitude,
        supported_coding_modes=supported,
        unsupported_coding_modes=unsupported,
    )
    return lock, capability


def require_text(value: object, label: str) -> str:
    if not isinstance(value, str) or not value:
        raise RunnerError(f"{label} is empty or not text")
    return value


def parse_limit(record: object, identity_key: str, label: str) -> tuple[object, int, float]:
    if not isinstance(record, dict):
        raise RunnerError(f"{label} is not a table")
    exact_keys(
        record,
        {identity_key, "peak_error_limit", "mean_squared_error_limit"},
        label,
    )
    identity = record[identity_key]
    if identity_key == "component":
        identity = bounded_int(identity, f"{label} component", 65_535)
    else:
        identity = require_text(identity, f"{label} alternative ID")
    peak = canary.non_negative_int(record["peak_error_limit"], f"{label} peak limit")
    mean = canary.non_negative_finite(
        record["mean_squared_error_limit"], f"{label} mean-squared limit"
    )
    return identity, peak, mean


def apply_variant_limits(
    selection: canary.ComparisonSelection, variant: dict[str, Any], input_path: str
) -> canary.ComparisonSelection:
    has_components = "component_limits" in variant
    has_alternatives = "alternative_limits" in variant
    if has_components == has_alternatives:
        raise RunnerError("derived-set variant must declare exactly one limit form")
    if selection.is_choice_group != has_alternatives:
        raise RunnerError("derived-set limit form disagrees with its reference contract")
    key = "alternative_limits" if has_alternatives else "component_limits"
    identity_key = "alternative_id" if has_alternatives else "component"
    limits = variant[key]
    if not isinstance(limits, list) or not limits:
        raise RunnerError(f"derived-set variant {key} is empty")
    parsed = [parse_limit(record, identity_key, f"derived-set {key}") for record in limits]
    identities = [identity for identity, _, _ in parsed]
    if len(identities) != len(set(identities)):
        raise RunnerError(f"derived-set variant repeats a {identity_key} limit")
    expected_identities = [
        case.id if has_alternatives else case.component for case in selection.alternatives
    ]
    if set(identities) != set(expected_identities):
        raise RunnerError("derived-set limits do not exactly cover the reference contract")
    by_identity = {identity: (peak, mean) for identity, peak, mean in parsed}
    alternatives = tuple(
        dataclasses.replace(
            case,
            input=input_path,
            peak_error_limit=by_identity[
                case.id if has_alternatives else case.component
            ][0],
            mean_squared_error_limit=by_identity[
                case.id if has_alternatives else case.component
            ][1],
        )
        for case in selection.alternatives
    )
    return dataclasses.replace(selection, alternatives=alternatives)


def load_derived_cases(
    suite: dict[str, Any],
    inventory: dict[str, Any],
    lock: common.Lock,
    capability: Capability,
    selected: DerivedSetClaim,
    read_capability: Callable[[str], canary.HtCapability],
) -> list[DerivedCase]:
    """Parse the selected claimed set, reading each variant's CAP through
    read_capability, which must see only verified materialised inputs."""
    if selected not in capability.derived_sets:
        raise RunnerError(
            f"the codec does not claim {selected.id} Profile {selected.profile} "
            f"Class {selected.compliance_class}"
        )
    plan = suite.get("decoded_pixel_comparison")
    if not isinstance(plan, dict) or plan.get("pack_id") != lock.pack_id:
        raise RunnerError("suite lacks a decoded-pixel plan for the locked pack")
    normalisation = plan.get("output_normalisation")
    if (
        not isinstance(normalisation, dict)
        or set(normalisation) != set(EXPECTED_NORMALISATION)
        or normalisation.get("order_dependent")
        != EXPECTED_NORMALISATION["order_dependent"]
        or not isinstance(normalisation.get("order_independent"), list)
        or len(normalisation["order_independent"])
        != len(set(normalisation["order_independent"]))
        or set(normalisation["order_independent"])
        != set(EXPECTED_NORMALISATION["order_independent"])
    ):
        raise RunnerError("decoded-pixel output normalisation contract is absent or altered")
    sets = plan.get("derived_sets")
    if not isinstance(sets, list):
        raise RunnerError("decoded-pixel plan lacks derived sets")
    matches = [
        record
        for record in sets
        if isinstance(record, dict)
        and record.get("id") == selected.id
        and record.get("profile") == selected.profile
        and record.get("compliance_class") == selected.compliance_class
    ]
    if len(matches) != 1:
        raise RunnerError("expected exactly one derived set matching the codec claim")
    derived = matches[0]
    exact_keys(
        derived,
        {"id", "profile", "compliance_class", "selection", "cases"},
        "derived set",
    )
    if derived["selection"] != SELECTION_RULE:
        raise RunnerError("derived-set selection rule is unsupported")
    records = derived["cases"]
    if not isinstance(records, list) or not records:
        raise RunnerError("derived set has no cases")
    paths = canary.inventory_paths(inventory)
    parsed: list[DerivedCase] = []
    case_ids: set[str] = set()
    observed_modes: set[str] = set()
    for record in records:
        if not isinstance(record, dict):
            raise RunnerError("derived set contains a non-table case")
        exact_keys(
            record, {"id", "coding_mode", "reference_case_id", "variants"},
            "derived-set case"
        )
        case_id = require_text(record["id"], "derived-set case ID")
        if case_id in case_ids:
            raise RunnerError("derived set repeats a case ID")
        case_ids.add(case_id)
        mode = require_text(record["coding_mode"], "derived-set coding mode")
        if mode not in CODING_MODES:
            raise RunnerError(f"derived-set coding mode is unsupported: {mode}")
        observed_modes.add(mode)
        reference_id = require_text(record["reference_case_id"], "reference case ID")
        reference = canary.load_comparison_selection(suite, inventory, lock, reference_id)
        scope = reference.alternatives[0]
        if (scope.compliance_class, scope.profile, scope.decoder) != (
            selected.compliance_class, selected.profile, "J2K"
        ):
            raise RunnerError(f"derived-set case {case_id} references another scope")
        variants = record["variants"]
        if not isinstance(variants, list) or not variants:
            raise RunnerError(f"derived-set case {case_id} has no variants")
        candidates: list[tuple[int, str, dict[str, Any], bool]] = []
        seen_b_magb: set[int] = set()
        seen_inputs: set[str] = set()
        for variant in variants:
            if not isinstance(variant, dict):
                raise RunnerError("derived-set case contains a non-table variant")
            allowed = {"input", "b_magb", "component_limits", "alternative_limits"}
            if not {"input", "b_magb"} <= set(variant) or set(variant) - allowed:
                raise RunnerError("derived-set variant fields disagree with the contract")
            input_path = common.safe_relative_path(variant["input"], "derived input")
            if PurePosixPath(input_path).suffix != ".j2k" or input_path not in paths:
                raise RunnerError("derived input is not an inventory-backed .j2k path")
            b_magb = bounded_int(variant["b_magb"], "B_MAGB", 255)
            if b_magb in seen_b_magb or input_path in seen_inputs:
                raise RunnerError("derived-set case repeats B_MAGB or input identity")
            seen_b_magb.add(b_magb)
            seen_inputs.add(input_path)
            # Validate every alternative threshold, including unselected variants.
            apply_variant_limits(reference, variant, input_path)
            try:
                ht = read_capability(input_path)
            except canary.RunnerError as error:
                raise RunnerError(f"derived input {input_path}: {error}") from error
            if ht.b_magb != b_magb:
                raise RunnerError(
                    f"derived input {input_path} CAP states B_MAGB {ht.b_magb}, "
                    f"but the catalogue records {b_magb}"
                )
            if b_magb <= capability.magnitude.applicable(ht):
                candidates.append((b_magb, input_path, variant, ht.htirv))
        if not candidates:
            parsed.append(DerivedCase(case_id, mode, None, None, None))
            continue
        b_magb, input_path, variant, htirv = max(
            candidates, key=lambda candidate: candidate[0]
        )
        comparison = apply_variant_limits(reference, variant, input_path)
        parsed.append(DerivedCase(case_id, mode, input_path, b_magb, comparison, htirv))
    if "HTONLY" not in observed_modes:
        raise RunnerError("derived set lacks the HT-only cases every claim covers")
    return parsed


def selected_cases(
    cases: list[DerivedCase], capability: Capability, report_all: bool
) -> list[DerivedCase]:
    allowed = CODING_MODES if report_all else capability.supported_coding_modes
    selected = [case for case in cases if case.coding_mode in allowed]
    if not selected:
        raise RunnerError("derived-set mode filtering selected no cases")
    return selected


def run_derived_case(
    codec: Path, pack_root: Path, case: DerivedCase, capability: Capability,
    timeout_seconds: float, *, caller_owned_output: bool = False,
    general_only: bool = False, max_threads: int | None = None
) -> CaseOutcome:
    if case.coding_mode in capability.unsupported_coding_modes:
        return CaseOutcome(case, "not-applicable", "deliberately unsupported coding mode")
    if case.comparison is None:
        return CaseOutcome(
            case,
            "not-applicable",
            "no B_MAGB variant does not exceed the applicable M_MAGB claim",
        )
    aggregates: list[tuple[str, canary.ComparisonResult]] = []
    failures: list[str] = []
    passing = 0
    for comparison in case.comparison.alternatives:
        try:
            result = canary.run_case(
                codec,
                pack_root,
                comparison,
                timeout_seconds,
                caller_owned_output=caller_owned_output,
                general_only=general_only,
                max_threads=max_threads,
            )
        except canary.RunnerError as error:
            failures.append(f"{comparison.id}: {error}")
            continue
        aggregates.append((comparison.id, result))
        passing += result.passed
        if passing >= case.comparison.minimum_passing:
            return CaseOutcome(case, "qualified", "in-limit decoded-pixel comparison", tuple(aggregates))
    diagnostic_parts = failures[:]
    if aggregates:
        diagnostic_parts.append("decoded samples exceed the comparison limits")
    diagnostic = "; ".join(diagnostic_parts) or "comparison contract was not satisfied"
    return CaseOutcome(case, "rejected", diagnostic, tuple(aggregates))


def print_outcome(result: CaseOutcome) -> None:
    # The output location appears only when the run asked for caller-owned
    # output, as in the canary's report.
    aggregates = [
        {
            "alternative": alternative,
            "component": aggregate.component,
            "route": aggregate.route,
            "peak_error": aggregate.peak_error,
            "mean_squared_error": aggregate.mean_squared_error,
            "peak_error_limit": aggregate.peak_error_limit,
            "mean_squared_error_limit": aggregate.mean_squared_error_limit,
            "passed": aggregate.passed,
            **({"output": aggregate.output} if aggregate.output is not None else {}),
        }
        for alternative, aggregate in result.aggregates
    ]
    htirv = "-" if result.case.htirv is None else str(result.case.htirv).lower()
    print(
        f"case={result.case.id} mode={result.case.coding_mode} "
        f"input={result.case.input or '-'} B_MAGB={result.case.b_magb if result.case.b_magb is not None else '-'} "
        f"HTIRV={htirv} "
        f"outcome={result.outcome} diagnostic={json.dumps(result.diagnostic, ensure_ascii=True)} "
        f"aggregate_errors={json.dumps(aggregates, sort_keys=True, separators=(',', ':'))}"
    )


def execute(arguments: argparse.Namespace) -> int:
    lock, capability = load_capability(arguments.lock.resolve())
    testdata_root = arguments.testdata.resolve()
    common.verify_catalogue_checkout(testdata_root, lock)
    suite, pack, inventory, _, default_root = common.validate_contract(testdata_root, lock)
    pack_root = (arguments.pack_root or default_root).resolve()
    asset_count, byte_count = common.verify_materialisation(pack_root, pack, inventory, lock)
    capabilities: dict[str, canary.HtCapability] = {}

    def read_capability(path: str) -> canary.HtCapability:
        if path not in capabilities:
            capabilities[path] = canary.read_ht_capability(pack_root / path)
        return capabilities[path]

    selected = arguments.selection
    cases = load_derived_cases(suite, inventory, lock, capability, selected, read_capability)
    cases = selected_cases(cases, capability, arguments.report_all)
    codec_identity = common.inspect_codec_identity(arguments.codec, False)
    print(
        f"verified catalogue {lock.catalogue_commit}; suite {lock.suite_id} r{lock.suite_revision}; "
        f"pack {lock.pack_id}@{lock.pack_version}"
    )
    print(
        f"verified archive SHA-256 {lock.archive_sha256}; {asset_count} assets "
        f"({byte_count} bytes); tree SHA-256 {lock.tree_sha256}"
    )
    print(
        f"codec claim derived_set={selected.id} profile={selected.profile} "
        f"class={selected.compliance_class} M_MAGB={capability.magnitude.m_magb} "
        f"HTIRV_M_MAGB={capability.magnitude.htirv_m_magb} "
        f"supported_modes={','.join(sorted(capability.supported_coding_modes))} "
        f"unsupported_modes={','.join(sorted(capability.unsupported_coding_modes)) or '-'}"
    )
    with common.snapshot_codec(codec_identity) as codec_snapshot:
        common.print_codec_identity(codec_identity, codec_snapshot)
        outcomes = [
            run_derived_case(
                codec_snapshot.path,
                pack_root,
                case,
                capability,
                arguments.timeout_seconds,
                caller_owned_output=arguments.caller_owned_output,
                general_only=arguments.general_only,
                max_threads=arguments.max_threads,
            )
            for case in cases
        ]
    common.verify_codec_identity_unchanged(codec_identity)
    for outcome in outcomes:
        print_outcome(outcome)
    qualified = sum(outcome.outcome == "qualified" for outcome in outcomes)
    rejected = sum(outcome.outcome == "rejected" for outcome in outcomes)
    not_applicable = sum(outcome.outcome == "not-applicable" for outcome in outcomes)
    print(
        f"aggregate qualified={qualified} rejected={rejected} "
        f"not-applicable={not_applicable} selected={len(outcomes)}"
    )
    return 1 if rejected else 0


def main() -> int:
    try:
        return execute(parse_args())
    except (RunnerError, canary.RunnerError, common.RunnerError) as error:
        print(f"layer2-derived-set: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
