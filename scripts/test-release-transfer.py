#!/usr/bin/env python3
"""Exercise the offline release selection, Cargo framing and stop conditions."""

from __future__ import annotations

import io
import sys
import tarfile
import tempfile
import unittest
import zipfile
from copy import deepcopy
from pathlib import Path
from unittest.mock import patch

sys.dont_write_bytecode = True

import release_transfer as transfer  # noqa: E402
from release_transfer import DIST, SELECTION, canonical, sha256_bytes  # noqa: E402

COMMIT, TREE = "1" * 40, "2" * 40
ORDER = SELECTION["rust"]
LINUX, WINDOWS, SOURCE = SELECTION["python"]
REBUILT = WINDOWS.replace("/dist/", "/rebuilt/")
INFO = b"Name: emuella-j2k\nVersion: 0.1.0\nRequires-Python: >=3.10\nRequires-Dist: numpy>=1.21.2\n"
CLEAR = {"warnings": {"invalid_categories": [], "invalid_badges": [], "other": []}}


def tar(files: dict[str, bytes]) -> bytes:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        for name, content in files.items():
            member = tarfile.TarInfo(name)
            member.size = len(content)
            archive.addfile(member, io.BytesIO(content))
    return buffer.getvalue()


def crate(name: str, extra: str = "") -> bytes:
    root = f"{name}-0.1.0"
    manifest = f"""[package]
name = "{name}"
version = "0.1.0"
rust-version = "1.97.1"
license = "{transfer.PACKAGE_POLICY[name].license_expression}"
description = "Testing"
homepage = "https://example.org"
repository = "https://example.org/source"
readme = "README.md"
{extra}"""
    return tar({
        f"{root}/Cargo.toml": manifest.encode(),
        f"{root}/README.md": "A × B\n".encode(),
        f"{root}/.cargo_vcs_info.json": canonical(
            {"git": {"sha1": COMMIT}, "path_in_vcs": "crates/" + name}),
    })


def wheel(path: str, info: bytes = INFO) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr(f"{DIST}.dist-info/METADATA", info)
        tag = Path(path).name.removeprefix(DIST + "-").removesuffix(".whl")
        archive.writestr(f"{DIST}.dist-info/WHEEL", f"Tag: {tag}\n")
    return buffer.getvalue()


class CargoTests(unittest.TestCase):
    def test_normalised_metadata_keeps_dependency_kinds_and_features(self):
        archive = crate("emuella-j2k-core", """
[features]
parallel = ["dep:rayon"]
[dependencies.rayon]
version = "1.11.0"
optional = true
[dependencies.emuella-j2k-codestream]
version = "0.1.0"
default-features = false
[dev-dependencies.emuella-j2k-codestream]
version = "0.1.0"
features = ["test-fixtures"]
[dev-dependencies.proptest]
version = "1.6"
""")
        meta = transfer.cargo_metadata(archive)
        self.assertEqual(meta["readme"], "A × B\n")
        self.assertIsNone(meta["documentation"])
        self.assertEqual(meta["features"], {"parallel": ["dep:rayon"]})
        normal, rayon, dev, test = meta["deps"]
        self.assertEqual(normal, {
            "name": "emuella-j2k-codestream", "kind": "normal", "version_req": "^0.1.0",
            "features": [], "optional": False, "default_features": False,
            "registry": None, "target": None,
        })
        self.assertEqual(dev, normal | {"kind": "dev", "features": ["test-fixtures"],
                                        "default_features": True})
        self.assertTrue(rayon["optional"])
        self.assertEqual(test["version_req"], "^1.6")
        with self.assertRaisesRegex(ValueError, "stale crate"):
            transfer.cargo_metadata(archive, commit="3" * 40)

    def test_unqualified_dependency_forms_fail(self):
        for spec in ('version = "0.2.0"', 'version = "0.1.0"\npath = "../test"'):
            with self.subTest(spec=spec), self.assertRaisesRegex(ValueError, "dependency"):
                transfer.cargo_metadata(crate("emuella-jpip-http", f"[dependencies.emuella-jpip]\n{spec}"))

    def test_decode_both_lengths_and_match_hash_and_exact_bytes(self):
        archive = crate("emuella-jpip")
        meta = transfer.cargo_metadata(archive)
        digest = sha256_bytes(canonical(meta))
        method, route, headers, body = transfer.request(meta, archive)
        self.assertEqual(headers["Authorization"], "dummy")
        self.assertEqual(int.from_bytes(body[:4], "little"), len(canonical(meta)))
        self.assertEqual(body[-len(archive):], archive)
        for bad in (body[:2], body[:-1], body + b"x", body[:-1] + b"x", b"\xff" * 4 + body[4:]):
            with self.assertRaises(ValueError):
                altered = headers | {"Content-Length": str(len(bad))}
                transfer.capture((method, route, altered, bad), archive, digest)
        with self.assertRaisesRegex(ValueError, "metadata"):
            transfer.capture(transfer.request(meta | {"deps": [{}]}, archive), archive, digest)

    def test_stop_until_response_index_and_download_agree(self):
        digest = "a" * 64
        name = "emuella-jpip"
        transfer.confirm(200, canonical(CLEAR), name, digest, digest, digest)
        for status, result, index, download in (
            (429, CLEAR, digest, digest), (200, {}, digest, digest),
            (200, CLEAR | {"errors": []}, digest, digest),
            (200, CLEAR | {"crate": {"name": "other"}}, digest, digest),
            (200, {"warnings": {"other": ["warning"]}}, digest, digest),
            (200, CLEAR, "pending", digest), (200, CLEAR, digest, "b" * 64),
        ):
            with self.subTest(status=status, result=result), self.assertRaises(ValueError):
                transfer.confirm(status, canonical(result), name, index, download, digest)
        with self.assertRaises(ValueError):
            transfer.confirm(200, b"{", name, digest, digest, digest)

    def test_resume_only_a_reconciled_prefix(self):
        files = {path: {"sha256": sha256_bytes(path.encode())} for path in ORDER}
        first, second = ORDER[:2]
        absent = dict.fromkeys(ORDER, "absent")
        verified = {first: files[first]["sha256"]}
        self.assertEqual(transfer.remaining(files, absent | verified, verified), ORDER[1:])
        for observed, receipts in (
            (absent | verified, {}), (absent | {first: "uncertain"}, {}),
            (absent | {first: "changed"}, verified), (absent, verified),
            (absent, {second: files[second]["sha256"]}), ({}, {}),
        ):
            with self.assertRaises(ValueError):
                transfer.remaining(files, observed, receipts)


class SelectionTests(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.root = Path(place.name)
        paths, sums = transfer.inventory()
        self.data = {path: f"Source {COMMIT}\n".encode() for path in paths}
        for path, name in zip(ORDER, transfer.RUST, strict=True):
            self.data[path] = crate(name)
        for path in (LINUX, WINDOWS):
            self.data[path] = wheel(path)
            self.data[path.split("/dist/")[0] + "/wheel-METADATA.txt"] = INFO
        self.data["linux/python/sdist-PKG-INFO.txt"] = INFO
        self.data[SOURCE] = self.data[SOURCE.replace("linux/", "windows/")] = tar(
            {f"{DIST}/PKG-INFO": INFO})
        for key, names in sums.items():
            self.data[key] = "".join(f"{sha256_bytes(self.data[path])}  {name}\n"
                                     for name, path in names.items()).encode()
        for path, raw in self.data.items():
            (self.root / path).parent.mkdir(exist_ok=True, parents=True)
            (self.root / path).write_bytes(raw)
        self.manifest = {
            "version": "0.1.0", "commit": COMMIT, "tree": TREE, "run_id": 1, "attempt": 1,
            "uploads": {
                key: {"id": i, "name": f"emuella-j2k-release-{label}-{COMMIT}",
                      "expires_at": "2099-01-01T00:00:00Z", "digest": "sha256:" + "1" * 64,
                      "size_in_bytes": 2}
                for i, (key, label) in enumerate(transfer.UPLOADS.items(), 1)
            },
            "files": {p: {"size": len(b), "sha256": sha256_bytes(b)} for p, b in self.data.items()},
            "selection": deepcopy(SELECTION),
            "cargo_metadata": {p: sha256_bytes(canonical(transfer.cargo_metadata(self.data[p])))
                               for p in ORDER},
        }

    def run_rehearsal(self):
        raw = canonical(self.manifest)
        return transfer.rehearse(self.root, raw, sha256_bytes(raw), COMMIT, TREE)

    def test_exact_paths_and_no_transport(self):
        with patch("socket.socket", side_effect=AssertionError), patch(
                "subprocess.Popen", side_effect=AssertionError):
            report = self.run_rehearsal()
        self.assertEqual([r["name"] for r in report["cargo"]], list(transfer.RUST))
        self.assertEqual(report["selection"]["python"], [LINUX, WINDOWS, SOURCE])
        self.assertNotIn(REBUILT, report["selection"]["python"])
        self.assertEqual(sum(map(len, report["selection"].values())), 18)

    def test_refuse_manifest_changes_stale_ids_and_expiry(self):
        raw = canonical(self.manifest)
        with self.assertRaisesRegex(ValueError, "manifest SHA-256"):
            transfer.rehearse(self.root, raw + b" ", sha256_bytes(raw), COMMIT, TREE)
        with self.assertRaisesRegex(ValueError, "stale"):
            transfer.rehearse(self.root, raw, sha256_bytes(raw), COMMIT, "b" * 40)
        duplicate = b'{"version":"0.1.0",' + raw[1:]
        with self.assertRaisesRegex(ValueError, "duplicate"):
            transfer.rehearse(self.root, duplicate, sha256_bytes(duplicate), COMMIT, TREE)
        self.manifest["uploads"]["linux"]["expires_at"] = "2000-01-01T00:00:00Z"
        with self.assertRaisesRegex(ValueError, "expired"):
            self.run_rehearsal()

    def test_altered_missing_extra_and_rebuilt_files(self):
        primary = self.root / WINDOWS
        primary.write_bytes(self.data[REBUILT])
        with self.assertRaisesRegex(ValueError, "wrong size"):
            self.run_rehearsal()
        primary.write_bytes(b"x" * len(self.data[WINDOWS]))
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.run_rehearsal()
        primary.unlink()
        with self.assertRaisesRegex(ValueError, "missing files"):
            self.run_rehearsal()
        primary.write_bytes(self.data[WINDOWS])
        (self.root / "extra.zip").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "extra"):
            self.run_rehearsal()

    def test_stale_source_or_checksum_record_even_if_repinned(self):
        for key in ("linux/c/tool-versions.txt", "windows/python/SHA256SUMS",
                    "cargo/release-evidence/cargo/SHA256SUMS"):
            stale = b"Source stale\n"
            (self.root / key).write_bytes(stale)
            entry = {"size": len(stale), "sha256": sha256_bytes(stale)}
            with patch.dict(self.manifest["files"], {key: entry}), self.assertRaisesRegex(
                    ValueError, "stale build|wrong hashes"):
                self.run_rehearsal()
            (self.root / key).write_bytes(self.data[key])

    def test_no_alternate_paths_or_order(self):
        for group, wrong in (("python", [LINUX, REBUILT, SOURCE]),
                             ("python", [LINUX, WINDOWS, SOURCE.replace("linux/", "windows/")]),
                             ("rust", ORDER[::-1]), ("c", SELECTION["cli"]), ("cli", [])):
            with patch.dict(self.manifest["selection"], {group: wrong}), self.assertRaisesRegex(
                    ValueError, "paths or release order"):
                self.run_rehearsal()

    def test_check_primary_metadata_and_both_source_archives(self):
        for replacement, message in (
            ({WINDOWS: wheel(LINUX)}, "ABI"),
            ({"linux/python/sdist-PKG-INFO.txt": b"changed"}, "stale metadata"),
            ({SOURCE: b"changed"}, "different source"),
        ):
            with self.assertRaisesRegex(ValueError, message):
                transfer.check_python(self.data | replacement)

    def test_block_dependants_after_unverified_dependency_or_ambiguous_response(self):
        absent = dict.fromkeys(ORDER, "absent")
        fault = crate(transfer.RUST[0], '[dependencies.emuella-jpip]\nversion = "0.1.0"')
        with self.assertRaisesRegex(ValueError, "unverified dependency"):
            transfer.rehearse_cargo(self.data | {ORDER[0]: fault}, self.manifest, absent, {})
        with patch.object(transfer, "confirm", side_effect=ValueError("uncertain")), patch.object(
                transfer, "capture", wraps=transfer.capture) as capture:
            with self.assertRaisesRegex(ValueError, "uncertain"):
                self.run_rehearsal()
            self.assertEqual(capture.call_count, 1)

    def test_resume_never_repeats_a_confirmed_request(self):
        verified = {path: self.manifest["files"][path]["sha256"] for path in ORDER[:-1]}
        observed = verified | {ORDER[-1]: "absent"}
        results = transfer.rehearse_cargo(self.data, self.manifest, observed, verified)
        self.assertEqual([item["name"] for item in results], ["emuella-jpip-http"])


if __name__ == "__main__":
    unittest.main()
