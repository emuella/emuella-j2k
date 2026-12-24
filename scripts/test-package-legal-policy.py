#!/usr/bin/env python3
"""Regression tests for canonical Cargo package legal-file contents."""

from __future__ import annotations

import sys
import tomllib
import unittest
from pathlib import Path

sys.dont_write_bytecode = True

from package_legal_policy import (  # noqa: E402
    OPENJPH_COMMIT,
    PACKAGE_POLICY,
    files_named_in,
    legal_content_errors,
    notice_errors,
)

ROOT = Path(__file__).resolve().parent.parent


def source_legal_files(package_name: str) -> dict[str, bytes]:
    package_root = ROOT / "crates" / package_name
    return {
        name: (package_root / name).read_bytes()
        for name in PACKAGE_POLICY[package_name].legal_file_sha256
    }


def replace(files: dict[str, bytes], name: str, old: bytes, new: bytes) -> None:
    files[name] = files[name].replace(old, new)


class PackageLegalPolicyTests(unittest.TestCase):
    def test_policy_covers_every_workspace_package(self) -> None:
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
        names = {
            tomllib.loads((ROOT / member / "Cargo.toml").read_text())["package"]["name"]
            for member in workspace["workspace"]["members"]
        }
        self.assertEqual(set(PACKAGE_POLICY), names)

    def test_checked_in_legal_files_match_canonical_policy(self) -> None:
        for package_name in PACKAGE_POLICY:
            with self.subTest(package=package_name):
                self.assertEqual(
                    legal_content_errors(
                        package_name, source_legal_files(package_name)
                    ),
                    [],
                )

    def test_truncated_apache_text_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k")
        files["LICENSE-APACHE-2.0"] = files["LICENSE-APACHE-2.0"][:-32]
        errors = legal_content_errors("emuella-j2k", files)
        self.assertTrue(any("legal file hash differs" in error for error in errors))

    def test_changed_openjph_commit_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-ht")
        replace(
            files,
            "THIRD_PARTY.md",
            OPENJPH_COMMIT.encode(),
            b"0" * len(OPENJPH_COMMIT),
        )
        errors = legal_content_errors("emuella-j2k-ht", files)
        self.assertTrue(any("legal file hash differs" in error for error in errors))
        self.assertIn("THIRD_PARTY.md omits the pinned OpenJPH commit", errors)

    def test_manifest_licences_match_canonical_policy(self) -> None:
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
        inherited = workspace["workspace"]["package"]["license"]
        for package_name, policy in PACKAGE_POLICY.items():
            with self.subTest(package=package_name):
                manifest = tomllib.loads(
                    (ROOT / "crates" / package_name / "Cargo.toml").read_text()
                )
                declared = manifest["package"]["license"]
                if declared == {"workspace": True}:
                    declared = inherited
                self.assertEqual(declared, policy.license_expression)

    def test_missing_upstream_path_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-python")
        replace(
            files,
            "THIRD_PARTY.md",
            b"src/core/coding/ojph_block_decoder64.cpp",
            b"src/core/coding/removed.cpp",
        )
        errors = legal_content_errors("emuella-j2k-python", files)
        self.assertTrue(any("omits upstream source path" in error for error in errors))

    def test_python_keeps_removed_input_in_its_history(self) -> None:
        path = "src/core/codestream/ojph_codestream_gen.cpp"
        digest = "7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9"
        policy = PACKAGE_POLICY["emuella-j2k-python"]
        self.assertEqual(policy.license_expression, "Apache-2.0 AND BSD-2-Clause")
        self.assertNotIn(path, policy.openjph.required_upstream_paths)
        for old, expected in (
            (path, f"THIRD_PARTY.md omits removed upstream source path: {path}"),
            (digest, f"THIRD_PARTY.md omits removed upstream SHA-256: {path}"),
        ):
            with self.subTest(removed=old):
                files = source_legal_files("emuella-j2k-python")
                replace(files, "THIRD_PARTY.md", old.encode(), b"removed")
                errors = legal_content_errors("emuella-j2k-python", files)
                self.assertIn(expected, errors)

    def test_python_removed_input_listed_as_current_is_rejected(self) -> None:
        path = "src/core/codestream/ojph_codestream_gen.cpp"
        files = source_legal_files("emuella-j2k-python")
        replace(
            files,
            "THIRD_PARTY.md",
            b"| `LICENSE` |",
            f"| `{path}` | since removed |\n| `LICENSE` |".encode(),
        )
        errors = legal_content_errors("emuella-j2k-python", files)
        self.assertIn(
            f"THIRD_PARTY.md lists a removed upstream input as current: {path}", errors
        )

    def test_codestream_declares_apache_only_and_keeps_its_history(self) -> None:
        policy = PACKAGE_POLICY["emuella-j2k-codestream"]
        self.assertEqual(policy.license_expression, "Apache-2.0")
        self.assertIsNone(policy.openjph)
        self.assertNotIn("LICENSE-BSD-2-CLAUSE", policy.legal_file_sha256)
        self.assertIsNotNone(policy.removed_openjph)

    def test_reintroduced_codestream_bsd_licence_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-codestream")
        files["LICENSE-BSD-2-CLAUSE"] = (
            ROOT / "crates" / "emuella-j2k-ht" / "LICENSE-BSD-2-CLAUSE"
        ).read_bytes()
        errors = legal_content_errors("emuella-j2k-codestream", files)
        self.assertIn("unexpected legal files: LICENSE-BSD-2-CLAUSE", errors)

    def test_codestream_removed_history_is_required(self) -> None:
        for old, expected in (
            (
                b"src/core/codestream/ojph_codestream_gen.cpp",
                "THIRD_PARTY.md omits removed upstream source path: "
                "src/core/codestream/ojph_codestream_gen.cpp",
            ),
            (
                b"7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9",
                "THIRD_PARTY.md omits removed upstream SHA-256: "
                "src/core/codestream/ojph_codestream_gen.cpp",
            ),
            (
                OPENJPH_COMMIT.encode(),
                "THIRD_PARTY.md omits the removed items' OpenJPH commit",
            ),
        ):
            with self.subTest(removed=old):
                files = source_legal_files("emuella-j2k-codestream")
                replace(files, "THIRD_PARTY.md", old, b"removed")
                errors = legal_content_errors("emuella-j2k-codestream", files)
                self.assertIn(expected, errors)

    def test_codestream_openjph_notice_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-codestream")
        files["NOTICE"] += b"\nThis product includes software derived from OpenJPH.\n"
        errors = legal_content_errors("emuella-j2k-codestream", files)
        self.assertIn(
            "NOTICE attributes OpenJPH to a package without derived source", errors
        )

    def test_missing_package_specific_holder_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-accel")
        replace(
            files,
            "LICENSE-BSD-2-CLAUSE",
            b"Intel Corporation",
            b"Removed Corporation",
        )
        errors = legal_content_errors("emuella-j2k-accel", files)
        self.assertTrue(any("omits copyright holder" in error for error in errors))

    def test_the_files_that_our_notices_name_are_found(self) -> None:
        compiled = [
            "THIRD_PARTY_DEPENDENCIES.md",
            "THIRD_PARTY_LICENSES/",
            "LICENSE-APACHE-2.0",
            "LICENSE-OPENJPH-BSD-2-CLAUSE",
            "THIRD_PARTY.md",
        ]
        expected = {
            "NOTICE": ["LICENSES/OpenJPH-BSD-2-Clause.txt", "THIRD_PARTY.md"],
            "crates/emuella-j2k-accel/NOTICE": ["LICENSE-BSD-2-CLAUSE", "THIRD_PARTY.md"],
            "crates/emuella-j2k-codestream/NOTICE": [],
            "crates/emuella-j2k-ht/NOTICE": ["LICENSE-BSD-2-CLAUSE", "THIRD_PARTY.md"],
            "crates/emuella-j2k-python/NOTICE": compiled,
            "crates/emuella-j2k-wasm/NOTICE": compiled,
        }
        found = {"NOTICE", *(p.relative_to(ROOT).as_posix() for p in ROOT.glob("crates/*/NOTICE"))}
        self.assertEqual(found, set(expected))
        for path, names in expected.items():
            with self.subTest(path=path):
                self.assertEqual(files_named_in((ROOT / path).read_text("utf-8")), names)

    def test_a_file_that_a_notice_names_has_to_be_beside_it(self) -> None:
        notices = {"a/NOTICE": b"See LICENSE-X, THIRD_PARTY.md and TEXTS/."}
        whole = {"a/NOTICE", "a/LICENSE-X", "a/THIRD_PARTY.md", "a/TEXTS/one"}
        self.assertEqual(notice_errors(notices, whole), [])
        for member, name in (
            ("a/LICENSE-X", "LICENSE-X"),
            ("a/THIRD_PARTY.md", "THIRD_PARTY.md"),
            ("a/TEXTS/one", "TEXTS/"),
        ):
            with self.subTest(member=member):
                self.assertEqual(
                    notice_errors(notices, whole - {member} | {f"b/{name}x"}),
                    [f"a/NOTICE names a file that is not there: {name}"],
                )

    def test_stale_openjpeg_attribution_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-ht")
        files["NOTICE"] += b"\nOpenJPEG\n"
        errors = legal_content_errors("emuella-j2k-ht", files)
        self.assertIn("stale openjpeg attribution in NOTICE", errors)

    def test_stale_hayro_attribution_is_rejected(self) -> None:
        files = source_legal_files("emuella-j2k-ht")
        files["THIRD_PARTY.md"] += b"\nHayro JPEG 2000\n"
        errors = legal_content_errors("emuella-j2k-ht", files)
        self.assertIn("stale hayro attribution in THIRD_PARTY.md", errors)


if __name__ == "__main__":
    unittest.main()
