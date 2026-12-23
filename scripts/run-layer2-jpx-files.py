#!/usr/bin/env python3
"""Measure the pinned JPX files against their references.

The suite's `jpx_file_comparison` binds the JPX files of ISO/IEC 15444-4:2024
Annex H.3 to TIFF references of their pictures. Annex H is informative and
states no error bounds, so this runner reports, for every channel, the peak
absolute and the mean-squared error and nothing else: it has no limit to pass,
and its results support no conformance claim. It also reports each rule of ISO/IEC
15444-2:2021 Annex M that the codec says the file breaks. A case that the codec
refuses as unsupported is reported as refused.

Annex H does not say which picture a reference shows. Each reference records how
the catalogue settled that. Where the file has other references of the same shape,
the picture is measured against those as well, to test the catalogue's mapping. A
result that contradicts it is reported, and no reference is exchanged.

The exit codes are those of run-layer2-extended-codestreams.py.
"""

from __future__ import annotations

import dataclasses
import importlib.util
import json
import math
from pathlib import Path
import re
import sys
from typing import Any


sys.dont_write_bytecode = True
EXTENDED_SCRIPT = Path(__file__).with_name("run-layer2-extended-codestreams.py")
EXTENDED_SPEC = importlib.util.spec_from_file_location("layer2_extended", EXTENDED_SCRIPT)
assert EXTENDED_SPEC is not None and EXTENDED_SPEC.loader is not None
extended = importlib.util.module_from_spec(EXTENDED_SPEC)
sys.modules[EXTENDED_SPEC.name] = extended
EXTENDED_SPEC.loader.exec_module(extended)
common = extended.common
RunnerError = extended.RunnerError

PLAN_KEYS = {
    "pack_id",
    "standard",
    "clauses",
    "retrieval_commit",
    "normative_status",
    "stated_error_bounds",
    "stated_picture_mapping",
    "acceptance",
    "cases",
    "discrepancies",
}
# What makes a result a measurement. A plan that says anything else needs
# another runner.
MEASURED_ONLY = {
    "normative_status": "informative",
    "stated_error_bounds": "none",
    "stated_picture_mapping": "none",
    "acceptance": "measured-only",
}
CASE_KEYS = {"id", "input", "description", "features", "pictures"}
FEATURES = frozenset(
    {
        "non-linear-transformation",
        "half-float-pixel-format",
        "multiple-compositing-layers",
        "fragment-table",
        "cross-reference",
    }
)
PICTURE_KEYS = {
    "width",
    "height",
    "components",
    "bits_per_sample",
    "signed",
    "pixel_format",
    "colour_space",
}
REFERENCE_KEYS = {
    "path",
    "mapping",
    "sample_format",
    "bits_per_sample",
    "extra_channel",
    "embedded_icc_profile",
}
DISCREPANCY_KEYS = {"cases", "source", "stated", "found"}
CHOICES = {
    "pixel_format": {"integer", "half-float"},
    "colour_space": {"srgb", "greyscale"},
    "mapping": {"sole-picture", "inferred-from-file-number", "inferred-from-picture-shape"},
    "sample_format": {"floating-point", "unsigned-integer"},
    "extra_channel": {"none", "constant-opaque"},
}
# The pictures and the output components that the worker takes.
MAX_PICTURES = 16
MAX_COMPONENTS = 3
# The peak of the difference of two 8-bit integers.
MAX_INTEGER_ERROR = 255
DEPARTURE = re.compile(
    r"departure=([A-Za-z0-9]+) clause=(M(?:\.[0-9]+)+) offset=([0-9]+) "
    r"leaves_doubt=(true|false)"
)


@dataclasses.dataclass(frozen=True)
class Reference:
    path: str
    # How the catalogue found which picture this shows; Annex H does not say.
    mapping: str
    sample_format: str
    bits_per_sample: int
    extra_channel: str
    embedded_icc_profile: bool


@dataclasses.dataclass(frozen=True)
class Picture:
    width: int
    height: int
    components: int
    bits_per_sample: int
    signed: bool
    pixel_format: str
    colour_space: str
    reference: Reference | None


@dataclasses.dataclass(frozen=True)
class JpxCase:
    id: str
    input: str
    features: tuple[str, ...]
    # The compositing layers in order. Layer i is codestream i.
    pictures: tuple[Picture, ...]


@dataclasses.dataclass(frozen=True)
class ChannelErrors:
    picture: int
    against: int
    channel: int
    samples: int
    peak_error: float
    mean_squared_error: float


@dataclasses.dataclass(frozen=True)
class CaseOutcome:
    case: JpxCase
    # "measured", "refused" or "failed".
    outcome: str
    diagnostic: str = ""
    # Records of the worker, one for each broken rule.
    departures: tuple[str, ...] = ()
    errors: tuple[ChannelErrors, ...] = ()


def choice(record: dict[str, Any], key: str, label: str) -> str:
    value = record[key]
    if not isinstance(value, str) or value not in CHOICES[key]:
        raise RunnerError(f"{label} has an unknown {key}")
    return value


def boolean(record: dict[str, Any], key: str, label: str) -> bool:
    if type(record[key]) is not bool:
        raise RunnerError(f"{label} {key} is not a boolean")
    return record[key]


def load_reference(record: object, paths: set[str], label: str) -> Reference:
    record = extended.exact_keys(record, REFERENCE_KEYS, label)
    return Reference(
        extended.inventory_file(record["path"], ".tif", paths, label),
        choice(record, "mapping", label),
        choice(record, "sample_format", label),
        extended.bounded_int(record["bits_per_sample"], 32, f"{label} bits_per_sample"),
        choice(record, "extra_channel", label),
        boolean(record, "embedded_icc_profile", label),
    )


def load_picture(record: object, paths: set[str], label: str) -> Picture:
    reference = None
    if isinstance(record, dict) and "reference" in record:
        record = dict(record)
        reference = load_reference(record.pop("reference"), paths, f"{label} reference")
    record = extended.exact_keys(record, PICTURE_KEYS, label)

    def bounded(key: str, maximum: int) -> int:
        return extended.bounded_int(record[key], maximum, f"{label} {key}")

    return Picture(
        bounded("width", extended.MAX_EXTENT),
        bounded("height", extended.MAX_EXTENT),
        bounded("components", MAX_COMPONENTS),
        bounded("bits_per_sample", 32),
        boolean(record, "signed", label),
        choice(record, "pixel_format", label),
        choice(record, "colour_space", label),
        reference,
    )


def load_jpx_cases(
    suite: dict[str, Any], inventory: dict[str, Any], lock: common.Lock
) -> tuple[JpxCase, ...]:
    plan = extended.exact_keys(suite.get("jpx_file_comparison"), PLAN_KEYS, "JPX-file plan")
    if plan["pack_id"] != lock.pack_id:
        raise RunnerError("JPX-file plan names another pack")
    for key, value in MEASURED_ONLY.items():
        if plan[key] != value:
            raise RunnerError(f"JPX-file plan's {key} is not {value!r}")
    records = plan["cases"]
    if not isinstance(records, list) or not records:
        raise RunnerError("JPX-file plan has no cases")
    paths = {asset["path"] for asset in inventory["assets"]}
    cases: list[JpxCase] = []
    bound: set[str] = set()
    for record in records:
        record = extended.exact_keys(record, CASE_KEYS, "JPX-file case")
        case_id = extended.require_name(record["id"], "JPX-file case ID")
        features = record["features"]
        if not isinstance(features, list) or not all(
            isinstance(feature, str) and feature in FEATURES for feature in features
        ):
            raise RunnerError(f"{case_id} has no usable list of features")
        pictures = record["pictures"]
        if not isinstance(pictures, list) or not 1 <= len(pictures) <= MAX_PICTURES:
            raise RunnerError(f"{case_id} has no usable list of pictures")
        extended.inventory_file(
            record["description"], ".txt", paths, f"{case_id} description"
        )
        case = JpxCase(
            case_id,
            extended.inventory_file(record["input"], ".jpx", paths, f"{case_id} input"),
            tuple(features),
            tuple(
                load_picture(picture, paths, f"{case_id} picture {index}")
                for index, picture in enumerate(pictures)
            ),
        )
        files = [case.input] + [
            picture.reference.path for picture in case.pictures if picture.reference
        ]
        if len(files) != len(set(files)) or bound & set(files):
            raise RunnerError("JPX-file plan binds a file twice")
        bound |= set(files)
        cases.append(case)
    identities = {case.id for case in cases}
    if len(identities) != len(cases):
        raise RunnerError("JPX-file plan repeats a case ID")
    if not isinstance(plan["discrepancies"], list):
        raise RunnerError("JPX-file plan has no list of discrepancies")
    for record in plan["discrepancies"]:
        record = extended.exact_keys(record, DISCREPANCY_KEYS, "JPX-file discrepancy")
        if not isinstance(record["cases"], list) or not set(record["cases"]) <= identities:
            raise RunnerError("JPX-file discrepancy is not of cases in the plan")
    return tuple(cases)


def fields_of(line: str) -> dict[str, str]:
    pairs = [token.partition("=")[::2] for token in line.split()]
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise RunnerError("codec worker returned an unexpected record")
    return fields


def picture_record(index: int, picture: Picture) -> dict[str, str]:
    """The worker's record of a picture that is as the case declares it."""
    return {
        "picture": str(index),
        "codestream": str(index),
        "width": str(picture.width),
        "height": str(picture.height),
        "components": str(picture.components),
        "bits_per_sample": str(picture.bits_per_sample),
        "signed": str(picture.signed).lower(),
        "pixel_format": picture.pixel_format,
        "colour_space": picture.colour_space,
        "source": {"integer": "rendered-layer", "half-float": "codestream-samples"}[
            picture.pixel_format
        ],
    }


def reference_record(index: int, picture: Picture, reference: Reference) -> dict[str, str]:
    """The worker's record of a reference that is as the case declares it."""
    return {
        "reference": str(index),
        "width": str(picture.width),
        "height": str(picture.height),
        "sample_format": reference.sample_format,
        "bits_per_sample": str(reference.bits_per_sample),
        "extra_channel": reference.extra_channel,
        "embedded_icc_profile": str(reference.embedded_icc_profile).lower(),
    }


def shape(picture: Picture) -> tuple[object, ...]:
    """What two pictures share when each can be compared with the reference of
    the other."""
    return (picture.width, picture.height, picture.components, picture.pixel_format)


def channel_errors(
    line: str, expected: tuple[int, int, int], picture: Picture
) -> ChannelErrors:
    fields = fields_of(line)
    try:
        errors = ChannelErrors(
            int(fields.pop("errors_of")),
            int(fields.pop("against")),
            int(fields.pop("channel")),
            int(fields.pop("samples")),
            float(fields.pop("peak_error")),
            float(fields.pop("mean_squared_error")),
        )
    except (ValueError, KeyError) as error:
        raise RunnerError("codec worker returned an invalid measurement") from error
    integer = picture.pixel_format == "integer"
    peak = errors.peak_error
    # A mean of squares lies between the peak's own share and its square. The
    # sum of the squares of numbers is rounded once for each sample.
    slack = 1e-12 if integer else 1e-9
    if (
        fields
        or (errors.picture, errors.against, errors.channel) != expected
        or errors.samples != picture.width * picture.height
        or not math.isfinite(peak)
        or not math.isfinite(errors.mean_squared_error)
        or peak < 0
        or (integer and not (peak.is_integer() and peak <= MAX_INTEGER_ERROR))
        or not peak**2 / errors.samples * (1 - slack)
        <= errors.mean_squared_error
        <= peak**2 * (1 + slack)
    ):
        raise RunnerError("codec worker returned an inconsistent measurement")
    return errors


def read_records(
    lines: list[str], case: JpxCase
) -> tuple[tuple[str, ...], tuple[ChannelErrors, ...]]:
    """The rules that the file breaks, and the errors, from what the worker
    printed, which must be as the case declares the file and its references."""
    count = next(
        (index for index, line in enumerate(lines) if not line.startswith("departure=")),
        len(lines),
    )
    departures = tuple(lines[:count])
    check_departures(departures)
    described = [picture_record(*one) for one in enumerate(case.pictures)] + [
        reference_record(index, picture, picture.reference)
        for index, picture in enumerate(case.pictures)
        if picture.reference
    ]
    records = lines[count:]
    if len(records) < len(described):
        raise RunnerError("codec worker did not describe each picture and reference")
    for line, expected in zip(records, described):
        found = fields_of(line)
        for key in expected.keys() | found.keys():
            if found.get(key) != expected.get(key):
                kind = next(iter(expected))
                raise RunnerError(
                    f"{kind} {expected[kind]} has {key} {found.get(key)}, "
                    f"but the case declares {expected.get(key)}"
                )
    pairs = [
        (index, against, channel)
        for index, picture in enumerate(case.pictures)
        for against, other in enumerate(case.pictures)
        if other.reference and shape(other) == shape(picture)
        for channel in range(picture.components)
    ]
    measured = records[len(described) :]
    if len(measured) != len(pairs):
        raise RunnerError("codec worker did not measure each channel against each reference")
    return departures, tuple(
        channel_errors(line, pair, case.pictures[pair[0]])
        for line, pair in zip(measured, pairs)
    )


def check_departures(lines: tuple[str, ...]) -> None:
    matches = [DEPARTURE.fullmatch(line) for line in lines]
    if None in matches or len({match[1] for match in matches}) != len(matches):
        raise RunnerError("codec worker returned an unexpected list of broken rules")


def measure_case(
    codec: Path,
    pack_root: Path,
    case: JpxCase,
    timeout_seconds: float,
    max_threads: int | None = None,
) -> CaseOutcome:
    """Read a case once, and measure every channel of every picture."""
    command = [
        str(codec),
        "measure-jpx",
        *(["--max-threads", str(max_threads)] if max_threads is not None else []),
        str(pack_root / case.input),
        *(
            str(pack_root / picture.reference.path) if picture.reference else "-"
            for picture in case.pictures
        ),
    ]
    outcome, diagnostic, lines = extended.run_worker(command, pack_root, timeout_seconds)
    try:
        if outcome == "measured":
            return CaseOutcome(case, outcome, diagnostic, *read_records(lines, case))
        check_departures(tuple(lines))
    except RunnerError as error:
        # The cases already measured keep their results.
        if outcome == "failed":
            return CaseOutcome(case, outcome, diagnostic)
        return CaseOutcome(case, "failed", str(error))
    return CaseOutcome(case, outcome, diagnostic, tuple(lines))


def mapping_test(outcome: CaseOutcome, index: int) -> str:
    """Whether the reference that the catalogue gives to picture `index` is
    nearer to it than every other that it was compared with."""
    distances: dict[int, float] = {}
    for errors in outcome.errors:
        if errors.picture == index:
            distances[errors.against] = (
                distances.get(errors.against, 0.0) + errors.mean_squared_error
            )
    own = distances.pop(index)
    if not distances:
        return "no-other-reference"
    nearest = min(distances.values())
    return "nearest" if own < nearest else "undecided" if own == nearest else "contradicted"


def print_outcome(outcome: CaseOutcome) -> None:
    case = outcome.case
    # The worker lists none when it could not read the file to its end.
    known = outcome.departures or outcome.outcome == "measured"
    broken = len(outcome.departures) if known else "unknown"
    print(
        f"case={case.id} input={case.input} features={','.join(case.features)} "
        f"pictures={len(case.pictures)} broken_rules={broken} "
        f"outcome={outcome.outcome}"
        + (
            f" diagnostic={json.dumps(outcome.diagnostic, ensure_ascii=True)}"
            if outcome.diagnostic
            else ""
        )
    )
    for departure in outcome.departures:
        print(f"case={case.id} {departure}")
    if outcome.outcome != "measured":
        return
    for index, picture in enumerate(case.pictures):
        reference = picture.reference
        print(
            f"case={case.id} picture={index} width={picture.width} height={picture.height} "
            f"components={picture.components} bits_per_sample={picture.bits_per_sample} "
            f"pixel_format={picture.pixel_format} colour_space={picture.colour_space} "
            + (
                f"reference={reference.path} mapping={reference.mapping} "
                f"mapping_test={mapping_test(outcome, index)} "
                f"embedded_icc_profile={str(reference.embedded_icc_profile).lower()}"
                if reference
                else "reference=none"
            )
        )
    for errors in outcome.errors:
        print(
            f"case={case.id} picture={errors.picture} "
            f"against={case.pictures[errors.against].reference.path} "
            f"use={'measurement' if errors.picture == errors.against else 'mapping-test'} "
            f"channel={errors.channel} samples={errors.samples} "
            f"peak_error={errors.peak_error:.17g} "
            f"mean_squared_error={errors.mean_squared_error:.17g}"
        )


def jpx_files() -> extended.Journey:
    return extended.Journey(
        load_jpx_cases,
        measure_case,
        print_outcome,
        (
            "measured only: Annex H states no error bounds, so no result is a pass",
            "Annex H does not say which picture a reference shows: a mapping that the "
            "catalogue inferred is tested where the file has other references like it",
            "no ICC profile of a reference is applied",
        ),
    )


def main() -> int:
    try:
        return extended.execute(extended.parse_args("JPX files"), jpx_files())
    except (RunnerError, common.RunnerError) as error:
        print(f"layer2-jpx-files: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
