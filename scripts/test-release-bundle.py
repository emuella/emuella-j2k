#!/usr/bin/env python3
"""Tests of the release archives' inspection and of the C library's description."""

from __future__ import annotations

import base64
import contextlib
import gzip
import hashlib
import importlib.util
import io
import json
import shutil
import stat
import sys
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path, PurePosixPath
from unittest import mock

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
import documentation_checks as docs  # noqa: E402


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(f"{name}.py"))
    script = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(script)
    return script


c_library = load_script("package-c-library")
cargo = load_script("check-package-contents")
consumers = load_script("use-crates")
distributions = load_script("check-python-distributions")
package_python = load_script("package-python")

NAME = "tool-1.0-target"
CONTENTS = release.Contents(
    name=NAME,
    files={"tool": b"\x7fELF program", "NOTICE": b"A notice.\n", "lib/tool.pc": b"Name: tool\n"},
    exceptions=frozenset({"tool", "lib/tool.pc"}),
    programs=frozenset({"tool"}),
)


class ArchiveTests(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.place = Path(temporary.name)
        dated = mock.patch.object(release, "answer", return_value="1700000000")
        dated.start()
        self.addCleanup(dated.stop)

    def tar(self, *members: tuple[str, bytes, int], link: str | None = None) -> Path:
        path = self.place / "archive.tar.gz"
        with tarfile.open(path, "w:gz") as output:
            for name, content, mode in members:
                member = tarfile.TarInfo(name)
                member.size, member.mode = len(content), mode
                output.addfile(member, io.BytesIO(content))
            if link is not None:
                member = tarfile.TarInfo(link)
                member.type, member.linkname = tarfile.SYMTYPE, "/etc/hostname"
                output.addfile(member)
        return path

    def members(self, **changed: bytes) -> list[tuple[str, bytes, int]]:
        files = CONTENTS.files | changed
        return [(f"{NAME}/{name}", content, 0o755 if name == "tool" else 0o644)
                for name, content in files.items()]

    def test_what_is_written_is_accepted_repeats_and_unpacks(self) -> None:
        for windows, suffix in ((False, ".tar.gz"), (True, ".zip")):
            with (
                self.subTest(suffix=suffix),
                mock.patch.multiple(release, WINDOWS=windows, SUFFIX=suffix),
            ):
                archive = release.package(CONTENTS, self.place / suffix)
                self.assertEqual(archive.name, NAME + suffix)
                first = archive.read_bytes()
                self.assertEqual(release.package(CONTENTS, self.place / suffix).read_bytes(), first)
                folder = release.unpack(archive, CONTENTS, self.place / f"unpacked{suffix}")
                for name, content in CONTENTS.files.items():
                    self.assertEqual((folder / name).read_bytes(), content)
                hashes = (self.place / suffix / "members-SHA256SUMS").read_text()
                self.assertEqual(len(hashes.splitlines()), len(CONTENTS.files))

    def test_a_changed_archive_is_refused(self) -> None:
        whole = self.members()
        cases = {
            "content differs: tool": lambda: self.tar(*self.members(tool=b"\x7fELF other")),
            "content differs: NOTICE": lambda: self.tar(*self.members(NOTICE=b"Another.\n")),
            "missing member: NOTICE": lambda: self.tar(*[m for m in whole if "NOTICE" not in m[0]]),
            "undeclared member: 'tool-1.0-target/extra.md'":
                lambda: self.tar(*whole, (f"{NAME}/extra.md", b"", 0o644)),
            "undeclared member: '../tool'": lambda: self.tar(*whole, ("../tool", b"", 0o644)),
            "undeclared member: '/tool-1.0-target/tool'":
                lambda: self.tar(*whole, (f"/{NAME}/tool", b"", 0o644)),
            "repeated member: NOTICE": lambda: self.tar(*whole, whole[1]),
            "wrong permission to execute: NOTICE":
                lambda: self.tar(*[(name, content, 0o755) for name, content, _ in whole]),
            "wrong permission to execute: tool":
                lambda: self.tar(*[(name, content, 0o644) for name, content, _ in whole]),
            "not a plain file: NOTICE":
                lambda: self.tar(*[m for m in whole if "NOTICE" not in m[0]], link=f"{NAME}/NOTICE"),
        }
        self.assertEqual(release.inspect(self.tar(*whole), CONTENTS), [])
        for error, archive in cases.items():
            with self.subTest(error=error):
                found = release.inspect(archive(), CONTENTS)
                self.assertIn(f"archive.tar.gz: {error}", found)

    def test_what_a_notice_names_has_to_be_there(self) -> None:
        naming = release.Contents(NAME, CONTENTS.files | {"NOTICE": b"See LICENSES/One.txt.\n"},
                                  CONTENTS.exceptions, CONTENTS.programs)
        with self.assertRaisesRegex(release.ReleaseError, "not there: LICENSES/One.txt"):
            release.package(naming, self.place)
        whole = release.Contents(NAME, naming.files | {"LICENSES/One.txt": b"A licence.\n"},
                                 CONTENTS.exceptions, CONTENTS.programs)
        release.package(whole, self.place)

    def test_the_project_s_own_notice_agrees_with_the_archives(self) -> None:
        with mock.patch.object(release, "answer", return_value=str(self.place)):
            notices = self.place / "share/doc/rust/COPYRIGHT-library.html"
            notices.parent.mkdir(parents=True)
            notices.write_bytes(b"")
            for crate in ("emuella-j2k-cli", "emuella-j2k-capi"):
                files = release.legal_files(crate)
                self.assertEqual(release.notice_errors({"NOTICE": files["NOTICE"]}, files), [])

    def test_a_damaged_archive_is_refused(self) -> None:
        path = self.tar(*self.members())
        path.write_bytes(path.read_bytes()[:60])
        self.assertIn("unreadable", release.inspect(path, CONTENTS)[0])
        path.write_bytes(gzip.compress(b"not a tar file" * 100))
        self.assertIn("unreadable", release.inspect(path, CONTENTS)[0])

    def test_a_link_in_a_zip_file_is_refused(self) -> None:
        path = self.place / "archive.zip"
        with zipfile.ZipFile(path, "w") as output:
            member = zipfile.ZipInfo(f"{NAME}/NOTICE")
            member.external_attr = (stat.S_IFLNK | 0o777) << 16
            output.writestr(member, "/etc/hostname")
        self.assertIn("archive.zip: not a plain file: NOTICE", release.inspect(path, CONTENTS))

    def test_what_the_policy_refuses_has_to_be_declared(self) -> None:
        undeclared = release.Contents(NAME, CONTENTS.files, frozenset({"tool"}), CONTENTS.programs)
        with self.assertRaisesRegex(release.ReleaseError, "unreviewed file type .pc"):
            release.package(undeclared, self.place)
        undeclared = release.Contents(NAME, CONTENTS.files, frozenset({"lib/tool.pc"}),
                                      CONTENTS.programs)
        with self.assertRaisesRegex(release.ReleaseError, "unreviewed file type <none>: tool"):
            release.package(undeclared, self.place)

    def test_the_clean_place_is_outside_the_repository_and_goes(self) -> None:
        with release.clean_place() as place:
            self.assertFalse(place.is_relative_to(release.ROOT))
            self.assertIn(" ", place.name)
        self.assertFalse(place.exists())
        with (
            mock.patch.object(release, "ROOT", self.place.resolve()),
            mock.patch.object(tempfile, "tempdir", str(self.place)),
            self.assertRaisesRegex(release.ReleaseError, "inside the repository"),
            release.clean_place(),
        ):
            pass

    def test_the_clean_environment_does_not_lead_back(self) -> None:
        leading = {"CARGO_TARGET_DIR", "PYTHONPATH", "LD_LIBRARY_PATH", "PKG_CONFIG_PATH", "CPATH"}
        with mock.patch.dict("os.environ", dict.fromkeys(leading, "x") | {"PATH": "y"}):
            environment = release.clean_environment()
        self.assertFalse(leading & environment.keys())
        self.assertEqual(environment["PATH"], "y")


class CrateTests(unittest.TestCase):
    def test_selected_archives_and_exact_application_dependencies(self):
        excluded = {
            "emuella-j2k-capi", "emuella-j2k-cli", "emuella-j2k-python",
            "emuella-j2k-wasm", "emuella-j2k-test-support",
        }
        self.assertEqual(set(release.RUST), set(cargo.PACKAGE_POLICY) - excluded)
        self.assertEqual(len(release.RUST), 11)
        version = cargo.package_version()
        for name in consumers.APPLICATIONS:
            root = release.ROOT if name == "emuella-j2k" else release.ROOT / "crates" / name
            text = (root / "README.md").read_text("utf-8")
            manifest, program = consumers.readme_project(name, version, text)
            self.assertIn("fn main()", program)
            self.assertEqual(tomllib.loads(manifest)["dependencies"][name], f"={version}")
            for bad in (text.replace(f'"={version}"', '{ git = "moving" }', 1),
                        text.replace("```rust", "```rust,ignore", 1)):
                with self.subTest(name=name), self.assertRaises(release.ReleaseError):
                    consumers.readme_project(name, version, bad)

    def test_release_notes_and_package_links_work_away_from_the_source_tree(self):
        version = cargo.package_version()
        source = f"docs/release-notes-{version}.md"
        notes = (release.ROOT / source).read_text("utf-8")
        self.assertTrue(notes.startswith(f"# Emuella {version}\n\n"))
        prefix = f"{docs.REPOSITORY}/blob/v{version}/"
        prose, _ = docs.prose_and_examples(notes, strict=False)
        docs.check_references(release.ROOT, source, prose, public_prefix=prefix)
        # The installation snippets must match those run by the archive consumers.
        http = (release.ROOT / "crates/emuella-jpip-http/README.md").read_text("utf-8")
        dependencies = http.split("```toml\n")[1].split("```")[0]
        self.assertIn(f"```toml\n{dependencies}```", notes)
        self.assertIn(f"<<'PY'\n{package_python.readme_example()}\nPY\n", notes)
        for link in ("application-api.md", docs.SAME_REPO + "docs/application-api.md",
                     prefix + "docs/missing.md", prefix + "docs/application-api.md#unknown"):
            with self.subTest(link=link), self.assertRaises(docs.DocumentationError):
                docs.check_references(release.ROOT, source, f"[link]({link})", public_prefix=prefix)

    def test_archive_binds_revision_and_contents_even_without_ci(self) -> None:
        crate = "emuella-jpip"
        source = release.ROOT / "crates" / crate
        files = {f.name: f.read_bytes() for f in source.iterdir() if f.is_file()}
        files["Cargo.toml.orig"] = files.pop("Cargo.toml")
        description = tomllib.loads(files["Cargo.toml.orig"].decode())["package"]["description"]
        files["Cargo.toml"] = (
            f'[package]\nname="emuella-jpip"\nversion="1"\nlicense="Apache-2.0"\n'
            f'description="{description}"\nreadme="README.md"\nrust-version="1.97.1"\n'
            f'repository="{docs.REPOSITORY}"\nhomepage="{docs.REPOSITORY}"\n'
        ).encode()
        vcs = {"git": {"sha1": "abc"}, "path_in_vcs": f"crates/{crate}"}
        files[".cargo_vcs_info.json"] = json.dumps(vcs).encode()
        files["Cargo.lock"] = b"version = 4"
        tracked = {f"crates/{crate}/{name}" for name in files}
        with tempfile.TemporaryDirectory() as temporary:
            def check(commit="abc", **changes):
                with tarfile.open(Path(temporary) / f"{crate}-1.crate", "w:gz") as output:
                    for name, data in (files | changes).items():
                        member = tarfile.TarInfo(f"{crate}-1/{name}")
                        member.size = len(data)
                        output.addfile(member, io.BytesIO(data))
                return cargo.check_archive(crate, "1", cargo.PACKAGE_POLICY[crate], commit,
                                           tracked, Path(temporary))

            self.assertEqual(check(), [])
            self.assertIn("stale, dirty or misplaced", " ".join(check("def")))
            for name in ("README.md", "extra.md"):
                self.assertIn("unexpected or stale", " ".join(check(**{name: b"unrelated"})))
            for key in ("readme", "rust-version", "homepage", "repository", "description"):
                altered = files["Cargo.toml"].replace(f'{key}="'.encode(), f'{key}="stale'.encode())
                self.assertIn(f"wrong normalised {key}", " ".join(check(**{"Cargo.toml": altered})))
            relative = files["README.md"] + b"\n[guide](../../docs/jpip.md)\n"
            self.assertIn("unexpected public reference", " ".join(check(**{"README.md": relative})))
            del files["Cargo.toml.orig"]
            self.assertIn("missing members", " ".join(check()))


class PythonTests(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.place = Path(temporary.name)

    def test_python_readme_and_project_urls_resolve(self):
        project = distributions.PROJECT["project"]
        self.assertEqual(project["readme"], "README.md")
        self.assertEqual(set(project["urls"]), {"Documentation", "Source", "Issues"})
        source = "crates/emuella-j2k-python/README.md"
        prose, _ = docs.prose_and_examples((release.ROOT / source).read_text("utf-8"), strict=False)
        links = "\n".join(f"[{key}]({value})" for key, value in project["urls"].items())
        docs.check_references(release.ROOT, source, prose + "\n" + links, public_prefix=docs.SAME_REPO)

    def test_notice_staging_never_replaces_a_file_and_cleans_up_after_failure(self):
        backend = package_python.emuella_build
        source = self.place / "share/doc/rust/COPYRIGHT-library.html"
        source.parent.mkdir(parents=True)
        source.write_bytes(b"notice")
        destination = self.place / release.RUST_NOTICES
        with (
            mock.patch.object(backend, "__file__", str(self.place / "backend.py")),
            mock.patch.object(backend.subprocess, "check_output", return_value=str(self.place)),
        ):
            with self.assertRaisesRegex(ValueError, "build failed"), backend.rust_notices():
                self.assertEqual(destination.read_bytes(), source.read_bytes())
                raise ValueError("build failed")
            self.assertFalse(destination.exists())
            destination.write_bytes(b"existing")
            with self.assertRaises(FileExistsError), backend.rust_notices():
                self.fail("overwrote an existing file")
            self.assertEqual(destination.read_bytes(), b"existing")

    def test_both_wheels_require_exact_members_notices_tags_records_and_binary(self):
        project = distributions.PROJECT["project"]
        info = distributions.INFO
        tag = "cp310-abi3-" + ("win_amd64" if release.WINDOWS else "manylinux_2_34_x86_64")
        wheel = self.place / f"{distributions.DIST}-{tag}.whl"
        binary = self.place / "extension"
        binary.write_bytes(b"\x7fELF from this build")
        metadata = [
            f"Name: {project['name']}", f"Version: {project['version']}",
            f"Summary: {project['description']}",
            f"Description-Content-Type: {distributions.MARKDOWN}",
            *[f"Project-URL: {key}, {value}" for key, value in project["urls"].items()],
            f"License-Expression: {project['license']}", f"License-File: {release.RUST_NOTICES}",
            f"Requires-Python: {project['requires-python']}",
            *[f"Requires-Dist: {value}" for value in project["dependencies"]],
            *[f"Classifier: {value}" for value in project["classifiers"]],
        ]
        raw = "\n".join(metadata).encode() + b"\n\n" + (package_python.CRATE / "README.md").read_bytes()
        notice = f"{info}/licenses/{release.RUST_NOTICES}"
        files = {
            package_python.MEMBER: binary.read_bytes(),
            "emuella_j2k/__init__.py": b"",
            f"{info}/METADATA": raw,
            f"{info}/WHEEL": f"Tag: {tag}\n".encode(),
            f"{info}/sboms/emuella-j2k-python.cyclonedx.json": b"{}",
            notice: b"rust notices",
        }

        def inspect(label, changes):
            members = files | changes
            record = []
            with zipfile.ZipFile(wheel, "w") as archive:
                for name, data in members.items():
                    if data is None:
                        continue
                    archive.writestr(name, data)
                    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).decode().rstrip("=")
                    record.append(f"{name},sha256={digest},{len(data)}\n")
                record.append(f"{info}/RECORD,,\n")
                archive.writestr(f"{info}/RECORD", "".join(record))
            errors = []
            distributions.check_wheel(wheel, binary, PurePosixPath(package_python.MEMBER),
                                      label, self.place, {release.RUST_NOTICES: files[notice]}, errors)
            return errors

        cases = [
            ({notice: None}, "missing members"),
            ({notice: b"outdated"}, "legal file content differs"),
            ({"extra.md": b"unexpected"}, "unexpected or missing"),
            ({package_python.MEMBER: b"another build"}, package_python.MEMBER),
            ({f"{info}/WHEEL": b"Tag: cp311-abi3-win_amd64\n"}, "unexpected platform"),
        ]
        for invalid, reason in (
            (raw.replace(b"Summary:", b"Stale:"), "Summary"),
            (raw.replace(b"Project-URL:", b"Missing:", 1), "Project-URL"),
            (raw.replace(b"Project-URL:", b"Project-URL: Issues, old\nProject-URL:", 1), "Project-URL"),
            (raw.replace(b"text/markdown", b"text/plain"), "Description-Content-Type"),
            (raw.split(b"\n\n", 1)[0], "long description"),
            (raw + b"stale text", "long description"),
        ):
            errors = []
            distributions.check_metadata(invalid, "sdist", {release.RUST_NOTICES}, errors)
            self.assertIn(reason, " ".join(errors))
            cases.append(({f"{info}/METADATA": invalid}, reason))
        for label in ("wheel", "rebuilt-wheel"):
            self.assertEqual(inspect(label, {}), [])
            for changes, message in cases:
                with self.subTest(label=label, changes=changes):
                    self.assertIn(message, " ".join(inspect(label, changes)))


class DescriptionTests(unittest.TestCase):
    """The actual discovery tool must agree with the packaged library."""

    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory(prefix="a (place) ")
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name).resolve()
        path = self.folder / c_library.PC
        path.parent.mkdir(parents=True)
        path.write_bytes(c_library.pkg_config_file("1.0"))

    def test_it_follows_the_folder(self) -> None:
        found = c_library.expand(self.folder / c_library.PC)
        self.assertEqual(Path(found["Cflags"][0][2:]).resolve(), self.folder / "include")
        self.assertEqual(Path(found["Libs"][0][2:]).resolve(), self.folder / "lib")
        self.assertTrue(found["Libs"][1].startswith("-lemuella_j2k_capi"))
        self.assertEqual(len(found["Libs.private"]), len(c_library.SYSTEM_LIBRARIES))

    @unittest.skipUnless(c_library.os.environ.get("PKG_CONFIG") or shutil.which("pkg-config")
                         or shutil.which("pkgconf"), "needs pkg-config")
    def test_pkg_config_reads_it_as_we_do(self) -> None:
        environment = release.clean_environment()
        found = c_library.flags(self.folder, environment)
        self.assertEqual(found["Libs.private"], [f"-l{n}" for n in c_library.SYSTEM_LIBRARIES])
        path = self.folder / c_library.PC
        # A field our parser ignores must still stop packaging on *both* platforms.
        original = path.read_bytes()
        parsed = c_library.expand(path)
        path.write_bytes(original + b"Requires: emuella-deliberately-missing\n")
        self.assertEqual(c_library.expand(path), parsed)
        with self.assertRaises(release.ReleaseError):
            c_library.flags(self.folder, environment)
        path.write_bytes(original)
        with (
            mock.patch.object(c_library, "expand", return_value=c_library.expand(path)
                              | {"Libs": ["-lother"]}),
            self.assertRaisesRegex(release.ReleaseError, "differently"),
        ):
            c_library.flags(self.folder, environment)

    def test_wrong_library_and_accidental_dynamic_linkage_fail(self) -> None:
        with mock.patch.object(release, "answer", return_value="loaded=wrong-library"):
            for link in ("shared", "static"):
                with self.assertRaisesRegex(release.ReleaseError, "loaded"):
                    c_library.run_consumer(Path("consumer"), self.folder, self.folder, {}, link)


class ArgumentTests(unittest.TestCase):
    def call(self, *arguments: str, more: str | None) -> tuple[int, mock.Mock]:
        make = mock.Mock()
        with (
            mock.patch.object(sys, "argv", ["script.py", *arguments]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            return release.main(make, "What it does.", more=more), make

    def test_others_follow_the_directory_only_where_the_script_takes_them(self) -> None:
        status, make = self.call("evidence", "python3.10", "python3.14", more="PYTHON")
        self.assertEqual(status, 0)
        make.assert_called_once_with(Path("evidence").resolve(), ["python3.10", "python3.14"])
        status, make = self.call(more="PYTHON")
        self.assertEqual(status, 0)
        make.assert_called_once_with(None, [])
        status, make = self.call("evidence", "python3.10", more=None)
        self.assertEqual(status, 2)
        make.assert_not_called()
        status, make = self.call("evidence", more=None)
        self.assertEqual(status, 0)
        make.assert_called_once_with(Path("evidence").resolve())


if __name__ == "__main__":
    unittest.main()
