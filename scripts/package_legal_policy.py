"""Canonical legal-file policy for completed Cargo source packages."""

from __future__ import annotations

import hashlib
import re
from dataclasses import dataclass
from pathlib import PurePosixPath
from typing import Collection, Mapping

APACHE = "Apache-2.0"
COMBINED = "Apache-2.0 AND BSD-2-Clause"
APACHE_2_0_SHA256 = "c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4"
OPENJPH_COMMIT = "2d0a033a135fb58dab87ea9551db8870e5b68548"
STALE_ATTRIBUTIONS = ("openjpeg", "hayro")

COMMON_OPENJPH_HOLDERS = (
    "Aous Naman",
    "Kakadu Software Pty Ltd, Australia",
    "The University of New South Wales",
)
EXTENDED_OPENJPH_HOLDERS = COMMON_OPENJPH_HOLDERS + (
    "Intel Corporation",
    "Osamu Watanabe",
)

HT_UPSTREAM_PATHS = (
    "src/core/coding/ojph_block_encoder.cpp",
    "src/core/coding/table0.h",
    "src/core/coding/table1.h",
    "src/core/coding/ojph_block_common.cpp",
    "src/core/coding/ojph_block_decoder32.cpp",
    "src/core/coding/ojph_block_decoder64.cpp",
    "src/core/coding/ojph_block_decoder_avx2.cpp",
    "LICENSE",
)
REMOVED_INPUTS_HEADING = "### Removed upstream inputs"


@dataclass(frozen=True)
class OpenJphRequirements:
    licence_file: str
    required_upstream_paths: tuple[str, ...]
    required_holders: tuple[str, ...]


@dataclass(frozen=True)
class RemovedOpenJphHistory:
    """Upstream inputs from which no source in the package derives any more.

    A package that still holds derived source lists these inputs only under
    `REMOVED_INPUTS_HEADING`. A package without derived source must not
    attribute OpenJPH in its `NOTICE`.
    """

    upstream_sha256: Mapping[str, str]


@dataclass(frozen=True)
class PackageLegalPolicy:
    license_expression: str
    legal_file_sha256: Mapping[str, str]
    openjph: OpenJphRequirements | None = None
    removed_openjph: RemovedOpenJphHistory | None = None


def apache_only_policy() -> PackageLegalPolicy:
    return PackageLegalPolicy(
        license_expression=APACHE,
        legal_file_sha256={"LICENSE-APACHE-2.0": APACHE_2_0_SHA256},
    )


PACKAGE_POLICY: Mapping[str, PackageLegalPolicy] = {
    "emuella-j2k": apache_only_policy(),
    "emuella-j2k-capi": apache_only_policy(),
    "emuella-j2k-accel": PackageLegalPolicy(
        license_expression=COMBINED,
        legal_file_sha256={
            "LICENSE-APACHE-2.0": APACHE_2_0_SHA256,
            "LICENSE-BSD-2-CLAUSE": "04c48b9bf08012b048477afc189a35db9f81a5ec580351434e71f3f8563b973d",
            "NOTICE": "27b2471df45cb29898fe03a3fa6e7b06a0d96134c9cc2474588301a8e90292cd",
            "THIRD_PARTY.md": "694040904a2159d573f22c05f0bfa006274a1f019612cd383e354d8a8751e3d7",
        },
        openjph=OpenJphRequirements(
            licence_file="LICENSE-BSD-2-CLAUSE",
            required_upstream_paths=("src/core/coding/ojph_block_decoder_avx2.cpp",),
            required_holders=EXTENDED_OPENJPH_HOLDERS,
        ),
    ),
    "emuella-j2k-cli": apache_only_policy(),
    # Approved maintainer decision 35: no file of this package derives from
    # OpenJPH, so it declares Apache-2.0 alone and keeps only the removed-item
    # history of `src/openjph_transfer.rs`.
    "emuella-j2k-codestream": PackageLegalPolicy(
        license_expression=APACHE,
        legal_file_sha256={
            "LICENSE-APACHE-2.0": APACHE_2_0_SHA256,
            "NOTICE": "7ec8c4e85df4313da9ebf33752fd2c9823fb79f64650c93cd2eeae54b1c895d7",
            "THIRD_PARTY.md": "13ac5cea54802e25a8daa96d144bbea56659018deb6e6015d708d15429749953",
        },
        removed_openjph=RemovedOpenJphHistory(
            upstream_sha256={
                "src/core/coding/ojph_block_decoder32.cpp": (
                    "6cc2ef065143c4fdc2e285010b5ebd51d082be695b7272b1d29af33b412abb49"
                ),
                "src/core/codestream/ojph_codestream_gen.cpp": (
                    "7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9"
                ),
            },
        ),
    ),
    "emuella-j2k-container": apache_only_policy(),
    "emuella-j2k-core": apache_only_policy(),
    "emuella-j2k-ht": PackageLegalPolicy(
        license_expression=COMBINED,
        legal_file_sha256={
            "LICENSE-APACHE-2.0": APACHE_2_0_SHA256,
            "LICENSE-BSD-2-CLAUSE": "cf85d9844ce5b731dc74042dd26339c2a910e1c4063c059059eb2cac0620b08d",
            "NOTICE": "230c99b40b1df0f10bbfbd6b2e9ec2950feadb889b1736c1d259831930de85f8",
            "THIRD_PARTY.md": "b9d5ebed8fd28d742d0c1de6822c5879a65b9bebc93e2f6f319dc61a58385024",
        },
        openjph=OpenJphRequirements(
            licence_file="LICENSE-BSD-2-CLAUSE",
            required_upstream_paths=HT_UPSTREAM_PATHS,
            required_holders=EXTENDED_OPENJPH_HOLDERS,
        ),
    ),
    "emuella-j2k-python": PackageLegalPolicy(
        license_expression=COMBINED,
        legal_file_sha256={
            "LICENSE-APACHE-2.0": APACHE_2_0_SHA256,
            "LICENSE-OPENJPH-BSD-2-CLAUSE": "cf85d9844ce5b731dc74042dd26339c2a910e1c4063c059059eb2cac0620b08d",
            "NOTICE": "09341dcd301814ca800cbc6d1596ebb95cc4a230d8b84bb9c2a89becbba5cc49",
            "THIRD_PARTY.md": "8f006a240e20aad4ea345d967bf21e14dd6c5c1c1e14b50378a90bb64e8e8e54",
        },
        openjph=OpenJphRequirements(
            licence_file="LICENSE-OPENJPH-BSD-2-CLAUSE",
            required_upstream_paths=HT_UPSTREAM_PATHS,
            required_holders=EXTENDED_OPENJPH_HOLDERS,
        ),
        removed_openjph=RemovedOpenJphHistory(
            upstream_sha256={
                "src/core/codestream/ojph_codestream_gen.cpp": (
                    "7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9"
                ),
            },
        ),
    ),
    "emuella-j2k-test-support": apache_only_policy(),
    "emuella-j2k-tier1": apache_only_policy(),
    "emuella-j2k-transform": apache_only_policy(),
    "emuella-j2k-icc": apache_only_policy(),
    "emuella-j2k-wasm": PackageLegalPolicy(
        license_expression=COMBINED,
        legal_file_sha256={
            "LICENSE-APACHE-2.0": APACHE_2_0_SHA256,
            "LICENSE-OPENJPH-BSD-2-CLAUSE": "cf85d9844ce5b731dc74042dd26339c2a910e1c4063c059059eb2cac0620b08d",
            "NOTICE": "51bfe1e677e0f42dcf49941c6d9e1b0987361653ff56eb0235847949eecb84fc",
            "THIRD_PARTY.md": "8d1b2fd4023cb1a587e26a033eeee8db48062d25d7c1ce5379bdf91137276fe8",
        },
        openjph=OpenJphRequirements(
            licence_file="LICENSE-OPENJPH-BSD-2-CLAUSE",
            required_upstream_paths=HT_UPSTREAM_PATHS,
            required_holders=EXTENDED_OPENJPH_HOLDERS,
        ),
        removed_openjph=RemovedOpenJphHistory(
            upstream_sha256={
                "src/core/codestream/ojph_codestream_gen.cpp": (
                    "7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9"
                ),
            },
        ),
    ),
    "emuella-jpip": apache_only_policy(),
    "emuella-jpip-http": apache_only_policy(),
}


def sha256_bytes(content: bytes) -> str:
    return hashlib.sha256(content).hexdigest()


def files_named_in(notice: str) -> list[str]:
    """The files and directories that a `NOTICE` names; a directory ends in `/`.

    A word is taken for a name if it has a `/`, a `_` or a suffix of a text file, or
    begins as our licence files do. A word taken wrongly makes the check fail.
    """
    words = (word.rstrip(".,;:") for word in re.findall(r"[\w./-]+", notice))
    named = re.compile(r".*[/_].*|.+\.(?:md|txt|html)|LICENSE-.+")
    return list(dict.fromkeys(word for word in words if named.fullmatch(word)))


def notice_errors(notices: Mapping[str, bytes], members: Collection[str]) -> list[str]:
    """Check that each file that a `NOTICE` names is in the package, beside it."""
    errors: list[str] = []
    for path, content in notices.items():
        for name in files_named_in(content.decode("utf-8", errors="replace")):
            wanted = (PurePosixPath(path).parent / name).as_posix()
            present = (
                any(member.startswith(f"{wanted}/") for member in members)
                if name.endswith("/")
                else wanted in members
            )
            if not present:
                errors.append(f"{path} names a file that is not there: {name}")
    return errors


def legal_content_errors(
    package_name: str,
    legal_files: Mapping[str, bytes],
) -> list[str]:
    """Validate exact legal bytes and package-specific provenance semantics."""
    policy = PACKAGE_POLICY[package_name]
    expected_names = set(policy.legal_file_sha256)
    actual_names = set(legal_files)
    errors: list[str] = []
    missing = expected_names - actual_names
    unexpected = actual_names - expected_names
    if missing:
        errors.append(f"missing legal files: {', '.join(sorted(missing))}")
    if unexpected:
        errors.append(f"unexpected legal files: {', '.join(sorted(unexpected))}")

    decoded: dict[str, str] = {}
    for name in sorted(expected_names & actual_names):
        content = legal_files[name]
        actual_hash = sha256_bytes(content)
        expected_hash = policy.legal_file_sha256[name]
        if actual_hash != expected_hash:
            errors.append(
                f"legal file hash differs: {name} "
                f"(expected {expected_hash}, got {actual_hash})"
            )
        try:
            decoded[name] = content.decode("utf-8")
        except UnicodeDecodeError:
            errors.append(f"legal file is not UTF-8: {name}")

    for name, text in decoded.items():
        lowered = text.casefold()
        for stale in STALE_ATTRIBUTIONS:
            if stale in lowered:
                errors.append(f"stale {stale} attribution in {name}")

    third_party = decoded.get("THIRD_PARTY.md", "")
    expected_commit_record = f"Pinned upstream commit: `{OPENJPH_COMMIT}`"
    current_inputs = third_party.partition(REMOVED_INPUTS_HEADING)[0]
    history = policy.removed_openjph
    if history is not None:
        if expected_commit_record not in third_party:
            errors.append("THIRD_PARTY.md omits the removed items' OpenJPH commit")
        for path, digest in history.upstream_sha256.items():
            if f"`{path}`" not in third_party:
                errors.append(f"THIRD_PARTY.md omits removed upstream source path: {path}")
            if f"`{digest}`" not in third_party:
                errors.append(f"THIRD_PARTY.md omits removed upstream SHA-256: {path}")
            if policy.openjph is not None and f"`{path}`" in current_inputs:
                errors.append(
                    f"THIRD_PARTY.md lists a removed upstream input as current: {path}"
                )
        if policy.openjph is None and "OpenJPH" in decoded.get("NOTICE", ""):
            errors.append("NOTICE attributes OpenJPH to a package without derived source")

    requirements = policy.openjph
    if requirements is None:
        return errors

    if expected_commit_record not in third_party:
        errors.append("THIRD_PARTY.md omits the pinned OpenJPH commit")
    for path in requirements.required_upstream_paths:
        if f"`{path}`" not in current_inputs:
            errors.append(f"THIRD_PARTY.md omits upstream source path: {path}")

    licence = decoded.get(requirements.licence_file, "")
    for holder in requirements.required_holders:
        if holder not in licence:
            errors.append(
                f"{requirements.licence_file} omits copyright holder: {holder}"
            )

    notice = " ".join(decoded.get("NOTICE", "").split())
    if "OpenJPH" not in notice or "BSD 2-Clause" not in notice:
        errors.append("NOTICE omits the OpenJPH BSD 2-Clause attribution")
    return errors
