#!/usr/bin/env python3
"""Run pinned decoded-pixel conformance comparisons.

Select one case or choice group by ID, or every record of one Part 4 compliance
class, Part 1 profile and decoder family. Class 0 compares the first codestream
component (ISO/IEC 15444-4:2024 B.2.3.1.2); Class 1 and Class 1HF compare the
decoded image component after any inverse ICT or RCT (B.2.5), so their worker
decodes every component and compares the listed one.

An HTJ2K record runs only when the codec's magnitude claim covers it: its
codestream's CAP marker must state the catalogued B_MAGB (ISO/IEC 15444-15
A.3.7), and the M_MAGB claim that applies to it, the HTIRV claim when Ccap15
bit 5 is set and the reversible claim otherwise (ISO/IEC 15444-4 6.4), must
reach both that B_MAGB and the record's minimum M_MAGB.
"""

from __future__ import annotations

import argparse
import dataclasses
import importlib.util
import json
import math
import os
from pathlib import Path, PurePosixPath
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

DEFAULT_CASE = "annex-c/class0-profile0/p0-01"
COMPLIANCE_CLASSES = ("0", "1", "1HF")
DECODER_FAMILIES = ("J2K", "HTJ2K")
ALL_COMPONENT_CLASSES = frozenset({"1", "1HF"})
MAXIMUM_RESOLUTION_REDUCTION = 5
# The codec worker names the decoder route that served each comparison, one
# name per `DecodeRoute` of emuella-j2k-core.
DECODE_ROUTES = frozenset(
    {
        "jp2-presentation",
        "jp2-high-precision-greyscale",
        "jp2-sycc-420",
        "ht-high-component",
        "ht-native-component-grid",
        "ht-lossy-full",
        "ht-lossless-native",
        "part1-p0-13-high-component-progression",
        "part1-p0-10-subsampled-reversible-mct",
        "owned-baseline",
        "ht-roi-window",
        "ht-lossy-partial",
        "ht-reduced-roi",
        "ht-reduced-heterogeneous-reversible",
        "ht-reduced-scalar-derived",
        "ht-reduced-six-level-irreversible-mct",
        "ht-reduced-two-level-reversible-mct",
        "ht-reduced-two-level-irreversible",
        "ht-codestream-component-zero",
        "part1-p0-08-heterogeneous-reversible",
        "part1-p0-07-progression-change",
        "part1-reduced-reversible-mct",
        "part1-reduced-irreversible-mct",
        "part1-reduced-heterogeneous-irreversible",
        "part1-reduced-roi-irreversible",
        "part1-selective",
        "part1-multitile-region",
        "compatibility-crop",
        "general-part1",
    }
)
# The route of the general Part 1 path, which `--general-only` requires.
GENERAL_ROUTE = "general-part1"
EXPECTED_RESULT_KEYS = {
    "component",
    "route",
    "width",
    "height",
    "samples",
    "peak_error",
    "mean_squared_error",
    "peak_error_limit",
    "mean_squared_error_limit",
    "passed",
}
# Part 1 A.5.2 signals Part i capabilities in Pcap bit 32 - i; Rsiz bit 14
# states that the main header carries a CAP marker segment.
PART15_PCAP_BIT = 1 << (32 - 15)
RSIZ_CAPABILITIES = 1 << 14
MARKER_SOC = 0xFF4F
MARKER_SIZ = 0xFF51
MARKER_CAP = 0xFF50
MARKER_SOT = 0xFF90
MAXIMUM_M_MAGB = 74


class RunnerError(Exception):
    """A decoded-pixel contract or execution failure."""


@dataclasses.dataclass(frozen=True)
class ComparisonCase:
    id: str
    input: str
    reference: str
    component: int
    output_window: bool
    resolution_reduction: int
    output_origin_x: int
    output_origin_y: int
    width: int
    height: int
    bits_per_sample: int
    signed: bool
    peak_error_limit: int
    mean_squared_error_limit: float
    compliance_class: str = "0"
    profile: int = 0
    decoder: str = "J2K"
    # Catalogued for HTJ2K records only: the codestream's B_MAGB and the least
    # M_MAGB a decoder needs to qualify on the record.
    b_magb: int | None = None
    minimum_m_magb: int | None = None

    @property
    def all_components(self) -> bool:
        """Whether the worker compares a decoded image component (B.2.5)."""
        return self.compliance_class in ALL_COMPONENT_CLASSES

    @property
    def before_component_transform(self) -> bool:
        """Whether the worker compares the codestream component before the
        inverse component transform (Class 0, B.2.3.1.2)."""
        return self.compliance_class == "0"


@dataclasses.dataclass(frozen=True)
class HtCapability:
    """Part 15 capabilities read from one codestream's CAP marker segment."""

    htirv: bool
    b_magb: int


@dataclasses.dataclass(frozen=True)
class MagnitudeClaims:
    """The codec's M_MAGB claims, kept apart for irreversible HT codestreams
    as ISO/IEC 15444-4 6.4 permits."""

    m_magb: int
    htirv_m_magb: int

    def applicable(self, capability: HtCapability) -> int:
        return self.htirv_m_magb if capability.htirv else self.m_magb


@dataclasses.dataclass(frozen=True)
class ComparisonSelection:
    id: str
    minimum_passing: int
    alternatives: tuple[ComparisonCase, ...]
    is_choice_group: bool


@dataclasses.dataclass(frozen=True)
class ComparisonResult:
    component: int
    width: int
    height: int
    samples: int
    peak_error: int
    mean_squared_error: float
    peak_error_limit: int
    mean_squared_error_limit: float
    passed: bool
    route: str
    # Where the worker decoded the compared samples, reported only when the
    # runner asked for caller-owned output: "caller-owned" or "owned".
    output: str | None = None


@dataclasses.dataclass(frozen=True)
class SelectionOutcome:
    selection: ComparisonSelection
    attempted: tuple[tuple[ComparisonCase, ComparisonResult], ...]
    failures: tuple[tuple[ComparisonCase, str], ...]

    @property
    def passing(self) -> int:
        return sum(result.passed for _, result in self.attempted)

    @property
    def passed(self) -> bool:
        return self.passing >= self.selection.minimum_passing

    @property
    def verdict(self) -> str:
        if self.passed:
            return "pass"
        return "fail" if self.attempted else "error"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify and run the pinned Layer 2 decoded-pixel canary."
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
    parser.add_argument(
        "--case", help=f"one case or choice group ID (default {DEFAULT_CASE})"
    )
    parser.add_argument(
        "--compliance-class",
        choices=COMPLIANCE_CLASSES,
        help="select every record of this Part 4 compliance class",
    )
    parser.add_argument(
        "--profile", type=int, choices=(0, 1), help="select every record of this profile"
    )
    parser.add_argument(
        "--decoder",
        choices=DECODER_FAMILIES,
        help="select every record qualifying this decoder family",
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
    selectors = (arguments.compliance_class, arguments.profile, arguments.decoder)
    if any(selector is not None for selector in selectors):
        if any(selector is None for selector in selectors):
            parser.error("--compliance-class, --profile and --decoder select together")
        if arguments.case is not None:
            parser.error("--case cannot be combined with record selection")
    elif arguments.case is None:
        arguments.case = DEFAULT_CASE
    return arguments


def b_magb_from_parameter(parameter: int) -> int:
    """B_MAGB from Ccap15 bits 0 to 4 (ISO/IEC 15444-15 A.3.7)."""
    if parameter == 0:
        return 8
    if parameter < 20:
        return parameter + 8
    if parameter < 31:
        return 4 * (parameter - 19) + 27
    return 74


def parse_ht_capability(data: bytes) -> HtCapability:
    """Read the Part 15 capabilities from a codestream's main header."""
    if len(data) < 4 or int.from_bytes(data[:2], "big") != MARKER_SOC:
        raise RunnerError("HT codestream does not begin with SOC")
    if int.from_bytes(data[2:4], "big") != MARKER_SIZ:
        raise RunnerError("HT codestream does not follow SOC with SIZ")
    offset = 2
    rsiz: int | None = None
    ccap15: int | None = None
    while True:
        if offset + 2 > len(data):
            raise RunnerError("HT codestream main header ends before SOT")
        marker = int.from_bytes(data[offset : offset + 2], "big")
        if marker == MARKER_SOT:
            break
        if offset + 4 > len(data) or marker >> 8 != 0xFF:
            raise RunnerError("HT codestream main header has a malformed marker segment")
        length = int.from_bytes(data[offset + 2 : offset + 4], "big")
        body = data[offset + 4 : offset + 2 + length]
        if length < 2 or len(body) != length - 2:
            raise RunnerError("HT codestream main header has a truncated marker segment")
        if marker == MARKER_SIZ:
            if rsiz is not None or len(body) < 2:
                raise RunnerError("HT codestream main header has a malformed SIZ")
            rsiz = int.from_bytes(body[:2], "big")
        elif marker == MARKER_CAP:
            if ccap15 is not None or len(body) < 4:
                raise RunnerError("HT codestream main header has a malformed CAP")
            pcap = int.from_bytes(body[:4], "big")
            if not pcap & PART15_PCAP_BIT or len(body) != 4 + 2 * pcap.bit_count():
                raise RunnerError("HT codestream CAP does not declare Part 15 capabilities")
            # Ccap entries follow in increasing Part order, that is from the
            # most significant Pcap bit down.
            index = (pcap & ~((PART15_PCAP_BIT << 1) - 1)).bit_count()
            ccap15 = int.from_bytes(body[4 + 2 * index : 6 + 2 * index], "big")
        offset += 2 + length
    if rsiz is None or not rsiz & RSIZ_CAPABILITIES or ccap15 is None:
        raise RunnerError("HT codestream main header lacks a signalled CAP marker")
    return HtCapability(
        htirv=bool(ccap15 & 0x20), b_magb=b_magb_from_parameter(ccap15 & 0x1F)
    )


def read_ht_capability(path: Path) -> HtCapability:
    try:
        data = path.read_bytes()
    except OSError as error:
        raise RunnerError(f"cannot read HT codestream: {error}") from error
    return parse_ht_capability(data)


def parse_magnitude_claims(claim: dict[str, Any]) -> MagnitudeClaims:
    return MagnitudeClaims(
        m_magb=non_negative_int(claim.get("m_magb"), "M_MAGB claim", MAXIMUM_M_MAGB),
        htirv_m_magb=non_negative_int(
            claim.get("htirv_m_magb"), "HTIRV M_MAGB claim", MAXIMUM_M_MAGB
        ),
    )


def load_magnitude_claims(path: Path) -> MagnitudeClaims:
    claim = common.load_toml(path).get("decoded_pixel_qualification")
    if not isinstance(claim, dict):
        raise RunnerError("lock lacks the decoded-pixel qualification claim")
    return parse_magnitude_claims(claim)


def require_magnitude_claim(
    case: ComparisonCase, capability: HtCapability, claims: MagnitudeClaims
) -> None:
    """Refuse an HTJ2K comparison that the codec's M_MAGB claim does not cover."""
    if case.b_magb is None or case.minimum_m_magb is None:
        raise RunnerError(f"{case.id} lacks its catalogued magnitude bounds")
    if capability.b_magb != case.b_magb:
        raise RunnerError(
            f"{case.id} CAP states B_MAGB {capability.b_magb}, "
            f"but the catalogue records {case.b_magb}"
        )
    claim = claims.applicable(capability)
    if claim < max(case.b_magb, case.minimum_m_magb):
        kind = "HTIRV" if capability.htirv else "reversible HT"
        raise RunnerError(
            f"{case.id} needs M_MAGB {max(case.b_magb, case.minimum_m_magb)}, "
            f"above the {kind} claim {claim}"
        )


def non_negative_int(value: object, label: str, maximum: int | None = None) -> int:
    if (
        not isinstance(value, int)
        or isinstance(value, bool)
        or value < 0
        or (maximum is not None and value > maximum)
    ):
        raise RunnerError(f"{label} is outside its supported integer range")
    return value


def positive_int(value: object, label: str, maximum: int | None = None) -> int:
    parsed = non_negative_int(value, label, maximum)
    if parsed == 0:
        raise RunnerError(f"{label} must be positive")
    return parsed


def non_negative_finite(value: object, label: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise RunnerError(f"{label} is not numeric")
    parsed = float(value)
    if not math.isfinite(parsed) or parsed < 0:
        raise RunnerError(f"{label} must be finite and non-negative")
    return parsed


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
            raise RunnerError(f"locked inventory repeats asset path {path}")
        paths.add(path)
    return paths


def load_comparison_case(
    suite: dict[str, Any],
    inventory: dict[str, Any],
    lock: common.Lock,
    case_id: str,
) -> ComparisonCase:
    selection = load_comparison_selection(suite, inventory, lock, case_id)
    if selection.is_choice_group or len(selection.alternatives) != 1:
        raise RunnerError(f"decoded-pixel selection {case_id} is not a scalar case")
    return selection.alternatives[0]


def decoded_pixel_records(
    suite: dict[str, Any], lock: common.Lock
) -> tuple[list[Any], list[Any]]:
    plan = suite.get("decoded_pixel_comparison")
    if not isinstance(plan, dict) or plan.get("pack_id") != lock.pack_id:
        raise RunnerError("suite lacks a decoded-pixel plan for the locked pack")
    if not isinstance(plan.get("standard"), str) or not plan["standard"]:
        raise RunnerError("decoded-pixel plan lacks its standards authority")
    clauses = plan.get("clauses")
    if (
        not isinstance(clauses, list)
        or not clauses
        or any(not isinstance(clause, str) or not clause for clause in clauses)
    ):
        raise RunnerError("decoded-pixel plan lacks clause authority")
    retrieval = plan.get("retrieval_commit")
    if (
        not isinstance(retrieval, str)
        or len(retrieval) != 40
        or any(character not in "0123456789abcdef" for character in retrieval)
    ):
        raise RunnerError("decoded-pixel plan has an invalid retrieval revision")
    cases = plan.get("cases", [])
    groups = plan.get("choice_groups", [])
    if not isinstance(cases, list) or not isinstance(groups, list) or not (cases or groups):
        raise RunnerError("decoded-pixel plan has no cases or choice groups")
    return cases, groups


def load_comparison_selection(
    suite: dict[str, Any],
    inventory: dict[str, Any],
    lock: common.Lock,
    selection_id: str,
) -> ComparisonSelection:
    cases, groups = decoded_pixel_records(suite, lock)
    case_matches = [
        case for case in cases if isinstance(case, dict) and case.get("id") == selection_id
    ]
    group_matches = [
        group for group in groups if isinstance(group, dict) and group.get("id") == selection_id
    ]
    if len(case_matches) + len(group_matches) != 1:
        raise RunnerError(
            f"expected one decoded-pixel case or choice group {selection_id}, "
            f"found {len(case_matches) + len(group_matches)}"
        )
    paths = inventory_paths(inventory)
    if case_matches:
        return scalar_selection(case_matches[0], paths)
    return choice_group_selection(group_matches[0], paths)


def load_matching_selections(
    suite: dict[str, Any],
    inventory: dict[str, Any],
    lock: common.Lock,
    compliance_class: str,
    profile: int,
    decoder: str,
) -> list[ComparisonSelection]:
    """Parse every record, then keep those of one class, profile and decoder."""
    cases, groups = decoded_pixel_records(suite, lock)
    paths = inventory_paths(inventory)
    selections: list[ComparisonSelection] = []
    for record in cases:
        if not isinstance(record, dict):
            raise RunnerError("decoded-pixel plan contains a non-table case")
        selections.append(scalar_selection(record, paths))
    for group in groups:
        if not isinstance(group, dict):
            raise RunnerError("decoded-pixel plan contains a non-table choice group")
        selections.append(choice_group_selection(group, paths))
    identities = [selection.id for selection in selections]
    if len(identities) != len(set(identities)):
        raise RunnerError("decoded-pixel plan repeats a case or choice-group ID")
    matching = [
        selection
        for selection in selections
        if (
            selection.alternatives[0].compliance_class,
            selection.alternatives[0].profile,
            selection.alternatives[0].decoder,
        )
        == (compliance_class, profile, decoder)
    ]
    if not matching:
        raise RunnerError(
            f"decoded-pixel plan has no Class {compliance_class} Profile {profile} "
            f"{decoder} records"
        )
    return matching


def record_scope(record: dict[str, Any], label: str) -> tuple[str, int, str]:
    compliance_class = record.get("compliance_class")
    if not isinstance(compliance_class, str) or compliance_class not in COMPLIANCE_CLASSES:
        raise RunnerError(f"{label} has an unknown compliance class")
    profile = non_negative_int(record.get("profile"), f"{label} profile", 1)
    if compliance_class == "1HF" and profile != 1:
        raise RunnerError(f"{label} places Class 1HF outside Profile 1")
    decoder = record.get("decoder")
    if not isinstance(decoder, str) or decoder not in DECODER_FAMILIES:
        raise RunnerError(f"{label} has an unknown decoder family")
    return compliance_class, profile, decoder


def scalar_selection(record: dict[str, Any], paths: set[str]) -> ComparisonSelection:
    selection_id = record.get("id")
    if not isinstance(selection_id, str) or not selection_id:
        raise RunnerError("decoded-pixel case lacks an ID")
    scope = record_scope(record, "decoded-pixel case")
    input_path = common.safe_relative_path(record.get("input"), "comparison input")
    comparison = comparison_from_record(
        selection_id, input_path, record, paths, scope, scalar=True
    )
    return ComparisonSelection(selection_id, 1, (comparison,), False)


def choice_group_selection(group: dict[str, Any], paths: set[str]) -> ComparisonSelection:
    selection_id = group.get("id")
    if not isinstance(selection_id, str) or not selection_id:
        raise RunnerError("decoded-pixel choice group lacks an ID")
    scope = record_scope(group, "decoded-pixel choice group")
    if scope[0] != "0":
        raise RunnerError("decoded-pixel choice groups belong only to Class 0")
    input_path = common.safe_relative_path(group.get("input"), "comparison input")
    if PurePosixPath(input_path).suffix != ".j2k" or input_path not in paths:
        raise RunnerError("choice-group input is not an inventory-backed .j2k path")
    alternatives = group.get("alternatives")
    if not isinstance(alternatives, list) or not alternatives:
        raise RunnerError("decoded-pixel choice group has no alternatives")
    minimum = positive_int(
        group.get("minimum_passing_alternatives"),
        "minimum passing alternatives",
        len(alternatives),
    )
    parsed: list[ComparisonCase] = []
    alternative_ids: set[str] = set()
    reference_paths: set[str] = set()
    for record in alternatives:
        if not isinstance(record, dict):
            raise RunnerError("decoded-pixel choice group contains a non-table alternative")
        alternative_id = record.get("id")
        if not isinstance(alternative_id, str) or not alternative_id:
            raise RunnerError("decoded-pixel alternative lacks an ID")
        if alternative_id in alternative_ids:
            raise RunnerError("decoded-pixel choice group repeats an alternative ID")
        alternative_ids.add(alternative_id)
        comparison = comparison_from_record(
            alternative_id, input_path, record, paths, scope, scalar=False
        )
        if comparison.reference in reference_paths:
            raise RunnerError("decoded-pixel choice group repeats a reference")
        reference_paths.add(comparison.reference)
        parsed.append(comparison)
    return ComparisonSelection(selection_id, minimum, tuple(parsed), True)


def comparison_from_record(
    comparison_id: str,
    input_path: str,
    record: dict[str, Any],
    paths: set[str],
    scope: tuple[str, int, str],
    *,
    scalar: bool,
) -> ComparisonCase:
    if scalar:
        input_path = common.safe_relative_path(record.get("input"), "comparison input")
    reference_path = common.safe_relative_path(
        record.get("reference"), "comparison reference"
    )
    if input_path == reference_path:
        raise RunnerError("comparison input and reference paths must differ")
    if PurePosixPath(input_path).suffix != ".j2k" or PurePosixPath(reference_path).suffix != ".pgx":
        raise RunnerError("comparison requires a .j2k input and .pgx reference")
    if input_path not in paths or reference_path not in paths:
        raise RunnerError("comparison input or reference is absent from the locked inventory")
    reduction = non_negative_int(
        record.get("resolution_reduction"),
        "resolution reduction",
        MAXIMUM_RESOLUTION_REDUCTION,
    )
    output_window = record.get("output_window", not scalar)
    if not isinstance(output_window, bool):
        raise RunnerError("comparison output-window flag is not Boolean")
    output_origin_x = non_negative_int(
        record.get("output_origin_x", 0), "output origin x", 0xFFFF_FFFF
    )
    output_origin_y = non_negative_int(
        record.get("output_origin_y", 0), "output origin y", 0xFFFF_FFFF
    )
    if not output_window and (output_origin_x != 0 or output_origin_y != 0):
        raise RunnerError("full-component comparison cannot select an output origin")
    signed = record.get("signed")
    if not isinstance(signed, bool):
        raise RunnerError("comparison signedness is not Boolean")
    compliance_class, profile, decoder = scope
    component = non_negative_int(record.get("component"), "component", 65_535)
    if compliance_class == "0" and component != 0:
        raise RunnerError("a Class 0 comparison compares only the first codestream component")
    if compliance_class in ALL_COMPONENT_CLASSES and output_window:
        raise RunnerError(f"a Class {compliance_class} comparison covers whole components")
    magnitude = {
        key: record[key] for key in ("b_magb", "minimum_m_magb") if key in record
    }
    if decoder == "HTJ2K":
        if set(magnitude) != {"b_magb", "minimum_m_magb"}:
            raise RunnerError("an HTJ2K comparison declares B_MAGB and minimum M_MAGB")
        for key, value in magnitude.items():
            magnitude[key] = non_negative_int(value, key, MAXIMUM_M_MAGB)
    elif magnitude:
        raise RunnerError("only HTJ2K comparisons declare magnitude bounds")
    comparison = ComparisonCase(
        id=comparison_id,
        input=input_path,
        reference=reference_path,
        component=component,
        output_window=output_window,
        resolution_reduction=reduction,
        output_origin_x=output_origin_x,
        output_origin_y=output_origin_y,
        width=positive_int(record.get("width"), "width", 0xFFFF_FFFF),
        height=positive_int(record.get("height"), "height", 0xFFFF_FFFF),
        bits_per_sample=positive_int(record.get("bits_per_sample"), "precision", 32),
        signed=signed,
        peak_error_limit=non_negative_int(
            record.get("peak_error_limit"), "peak-error limit"
        ),
        mean_squared_error_limit=non_negative_finite(
            record.get("mean_squared_error_limit"), "mean-squared-error limit"
        ),
        compliance_class=compliance_class,
        profile=profile,
        decoder=decoder,
        **magnitude,
    )
    scale = 1 << comparison.resolution_reduction
    for value, label in (
        (comparison.output_origin_x * scale, "scaled output origin x"),
        (comparison.output_origin_y * scale, "scaled output origin y"),
        (comparison.width * scale, "scaled output width"),
        (comparison.height * scale, "scaled output height"),
    ):
        if value > 0xFFFF_FFFF:
            raise RunnerError(f"{label} exceeds the codec coordinate range")
    return comparison


def parse_worker_output(
    output: str,
    case: ComparisonCase,
    *,
    caller_owned_output: bool = False,
    general_only: bool = False,
) -> ComparisonResult:
    fields: dict[str, str] = {}
    for token in output.strip().split():
        key, separator, value = token.partition("=")
        if not separator or not key or not value or key in fields:
            raise RunnerError("codec worker returned a malformed aggregate record")
        fields[key] = value
    expected_keys = EXPECTED_RESULT_KEYS | ({"output"} if caller_owned_output else set())
    if set(fields) != expected_keys:
        raise RunnerError("codec worker returned an unexpected aggregate record")
    output_location = fields.get("output")
    if output_location is not None and output_location not in ("caller-owned", "owned"):
        raise RunnerError("codec worker named an unknown output location")
    if output_location == "owned" and (case.output_window or case.resolution_reduction):
        raise RunnerError(
            "codec worker did not decode a partial comparison into caller-owned planes"
        )
    try:
        result = ComparisonResult(
            component=int(fields["component"]),
            width=int(fields["width"]),
            height=int(fields["height"]),
            samples=int(fields["samples"]),
            peak_error=int(fields["peak_error"]),
            mean_squared_error=float(fields["mean_squared_error"]),
            peak_error_limit=int(fields["peak_error_limit"]),
            mean_squared_error_limit=float(fields["mean_squared_error_limit"]),
            passed={"true": True, "false": False}[fields["passed"]],
            route=fields["route"],
            output=output_location,
        )
    except (ValueError, KeyError) as error:
        raise RunnerError("codec worker returned invalid aggregate values") from error
    if result.route not in DECODE_ROUTES:
        raise RunnerError("codec worker named an unknown decode route")
    if general_only and result.route != GENERAL_ROUTE:
        raise RunnerError(
            "codec worker did not decode a general-only comparison through the "
            "general Part 1 path"
        )
    expected_samples = case.width * case.height
    if (
        result.component != case.component
        or result.width != case.width
        or result.height != case.height
        or result.samples != expected_samples
        or result.peak_error < 0
        or not math.isfinite(result.mean_squared_error)
        or result.mean_squared_error < 0
        or result.peak_error_limit != case.peak_error_limit
        or result.mean_squared_error_limit != case.mean_squared_error_limit
    ):
        raise RunnerError("codec worker aggregates disagree with the comparison contract")
    expected_pass = (
        result.peak_error <= result.peak_error_limit
        and result.mean_squared_error <= result.mean_squared_error_limit
    )
    if result.passed != expected_pass:
        raise RunnerError("codec worker pass state disagrees with its aggregates")
    return result


def run_case(
    codec: Path,
    pack_root: Path,
    case: ComparisonCase,
    timeout_seconds: float,
    *,
    caller_owned_output: bool = False,
    general_only: bool = False,
) -> ComparisonResult:
    command = [
        str(codec),
        "compare-pgx",
        str(pack_root / case.input),
        str(pack_root / case.reference),
        "--component",
        str(case.component),
        *(["--all-components"] if case.all_components else []),
        *(["--before-component-transform"] if case.before_component_transform else []),
        *(["--caller-owned-output"] if caller_owned_output else []),
        *(["--general-only"] if general_only else []),
        "--output-window" if case.output_window else "--full-component",
        "--resolution-reduction",
        str(case.resolution_reduction),
        "--output-origin-x",
        str(case.output_origin_x),
        "--output-origin-y",
        str(case.output_origin_y),
        "--width",
        str(case.width),
        "--height",
        str(case.height),
        "--bits-per-sample",
        str(case.bits_per_sample),
        "--signed" if case.signed else "--unsigned",
        "--peak-error-limit",
        str(case.peak_error_limit),
        "--mean-squared-error-limit",
        repr(case.mean_squared_error_limit),
    ]
    try:
        completed = subprocess.run(
            command, capture_output=True, text=True, timeout=timeout_seconds
        )
    except subprocess.TimeoutExpired as error:
        raise RunnerError("codec worker exceeded the finite timeout") from error
    except OSError as error:
        raise RunnerError(f"cannot invoke codec worker: {error}") from error
    if not completed.stdout.strip():
        outcome = (
            f"signal {-completed.returncode}"
            if completed.returncode < 0
            else f"exit {completed.returncode}"
        )
        diagnostic = " ".join(completed.stderr.strip().split())
        pack_prefix = str(pack_root) + os.sep
        diagnostic = diagnostic.replace(pack_prefix, "")
        detail = f": {diagnostic}" if diagnostic else ""
        raise RunnerError(
            f"codec worker produced no aggregate record ({outcome}){detail}"
        )
    result = parse_worker_output(
        completed.stdout,
        case,
        caller_owned_output=caller_owned_output,
        general_only=general_only,
    )
    if completed.returncode == 0 and result.passed:
        return result
    if completed.returncode == 2 and not result.passed:
        return result
    raise RunnerError("codec worker exit state disagrees with its aggregate record")


def run_selection(
    codec: Path,
    pack_root: Path,
    selection: ComparisonSelection,
    timeout_seconds: float,
    *,
    caller_owned_output: bool = False,
    general_only: bool = False,
) -> SelectionOutcome:
    """Run alternatives in catalogue order until the selection's minimum pass."""
    attempted: list[tuple[ComparisonCase, ComparisonResult]] = []
    failures: list[tuple[ComparisonCase, str]] = []
    passing = 0
    for case in selection.alternatives:
        try:
            result = run_case(
                codec,
                pack_root,
                case,
                timeout_seconds,
                caller_owned_output=caller_owned_output,
                general_only=general_only,
            )
        except RunnerError as error:
            failures.append((case, str(error)))
            continue
        attempted.append((case, result))
        passing += result.passed
        if passing >= selection.minimum_passing:
            break
    return SelectionOutcome(selection, tuple(attempted), tuple(failures))


def print_outcome(outcome: SelectionOutcome) -> None:
    selection = outcome.selection
    first = selection.alternatives[0]
    scope = (
        f"class={first.compliance_class} profile={first.profile} decoder={first.decoder}"
    )
    for case, result in outcome.attempted:
        alternative = f" alternative={case.id}" if selection.is_choice_group else ""
        print(
            f"case={selection.id}{alternative} {scope} input={case.input} "
            f"reference={case.reference} component={result.component} "
            f"route={result.route} "
            f"width={result.width} height={result.height} samples={result.samples} "
            f"peak_error={result.peak_error} "
            f"mean_squared_error={result.mean_squared_error:.17g} "
            f"peak_error_limit={result.peak_error_limit} "
            f"mean_squared_error_limit={result.mean_squared_error_limit:.17g} "
            f"passed={str(result.passed).lower()}"
            + (f" output={result.output}" if result.output is not None else "")
        )
    for case, diagnostic in outcome.failures:
        alternative = f" alternative={case.id}" if selection.is_choice_group else ""
        print(
            f"case={selection.id}{alternative} {scope} input={case.input} "
            f"reference={case.reference} component={case.component} "
            f"outcome=error diagnostic={json.dumps(diagnostic, ensure_ascii=True)}"
        )
    print(
        f"verdict case={selection.id} {scope} verdict={outcome.verdict} "
        f"passing={outcome.passing} minimum_passing={selection.minimum_passing}"
    )


def execute(arguments: argparse.Namespace) -> int:
    lock = common.load_lock(arguments.lock.resolve())
    testdata_root = arguments.testdata.resolve()
    common.verify_catalogue_checkout(testdata_root, lock)
    suite, pack, inventory, _, default_root = common.validate_contract(testdata_root, lock)
    if arguments.case is not None:
        selections = [load_comparison_selection(suite, inventory, lock, arguments.case)]
    else:
        selections = load_matching_selections(
            suite,
            inventory,
            lock,
            arguments.compliance_class,
            arguments.profile,
            arguments.decoder,
        )
    pack_root = (arguments.pack_root or default_root).resolve()
    asset_count, byte_count = common.verify_materialisation(pack_root, pack, inventory, lock)
    ht_cases = [
        case
        for selection in selections
        for case in selection.alternatives
        if case.decoder == "HTJ2K"
    ]
    if ht_cases:
        claims = load_magnitude_claims(arguments.lock.resolve())
        for case in ht_cases:
            require_magnitude_claim(
                case, read_ht_capability(pack_root / case.input), claims
            )
    codec_identity = common.inspect_codec_identity(arguments.codec, arguments.unbound_codec)
    print(
        f"verified catalogue {lock.catalogue_commit}; suite {lock.suite_id} "
        f"r{lock.suite_revision}; pack {lock.pack_id}@{lock.pack_version}"
    )
    print(
        f"verified archive SHA-256 {lock.archive_sha256}; {asset_count} assets "
        f"({byte_count} bytes); tree SHA-256 {lock.tree_sha256}"
    )
    with common.snapshot_codec(codec_identity) as codec_snapshot:
        common.print_codec_identity(codec_identity, codec_snapshot)
        outcomes = [
            run_selection(
                codec_snapshot.path,
                pack_root,
                selection,
                arguments.timeout_seconds,
                caller_owned_output=arguments.caller_owned_output,
                general_only=arguments.general_only,
            )
            for selection in selections
        ]
    common.verify_codec_identity_unchanged(codec_identity)
    if arguments.case is not None:
        outcome = outcomes[0]
        if not outcome.attempted:
            # A single requested comparison that cannot execute is a runner error.
            raise RunnerError(
                "no decoded-pixel comparison could be executed: "
                + "; ".join(f"{case.id}: {error}" for case, error in outcome.failures)
            )
    for outcome in outcomes:
        print_outcome(outcome)
    if arguments.case is None:
        counts = {
            verdict: sum(outcome.verdict == verdict for outcome in outcomes)
            for verdict in ("pass", "fail", "error")
        }
        print(
            f"selection class={arguments.compliance_class} profile={arguments.profile} "
            f"decoder={arguments.decoder} records={len(outcomes)} "
            f"passed={counts['pass']} failed={counts['fail']} errors={counts['error']} "
            f"all_passed={str(counts['pass'] == len(outcomes)).lower()}"
        )
    return 0 if all(outcome.passed for outcome in outcomes) else 1


def main() -> int:
    try:
        return execute(parse_args())
    except (RunnerError, common.RunnerError) as error:
        print(f"layer2-decoded-pixel-canary: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
