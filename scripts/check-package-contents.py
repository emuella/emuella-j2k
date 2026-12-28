#!/usr/bin/env python3
"""Verify release archives after `cargo package --workspace --locked`."""

from __future__ import annotations

import json
import sys
import tarfile
from pathlib import Path, PurePosixPath

import tomllib

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
from documentation_checks import (  # noqa: E402
    DocumentationError,
    SAME_REPO,
    check_references,
    prose_and_examples,
)
from public_tree_policy import content_policy_errors  # noqa: E402
from package_legal_policy import (  # noqa: E402
    PACKAGE_POLICY,
    PackageLegalPolicy,
    legal_content_errors,
    notice_errors,
)

ROOT = Path(__file__).resolve().parent.parent
WORKSPACE = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]


def workspace_package_names() -> set[str]:
    names: set[str] = set()
    for relative in WORKSPACE["members"]:
        member = tomllib.loads(
            (ROOT / relative / "Cargo.toml").read_text(encoding="utf-8")
        )
        names.add(member["package"]["name"])
    return names


def package_version() -> str:
    return WORKSPACE["package"]["version"]


def archive_text(archive: tarfile.TarFile, member_name: str) -> str:
    member = archive.getmember(member_name)
    extracted = archive.extractfile(member)
    if extracted is None:
        raise ValueError(f"archive member is not a regular file: {member_name}")
    return extracted.read().decode("utf-8")


def dependency_path_errors(manifest: dict[str, object]) -> list[str]:
    errors: list[str] = []

    def visit(node: object, location: str) -> None:
        if not isinstance(node, dict):
            return
        for key, value in node.items():
            child_location = f"{location}.{key}" if location else str(key)
            if key in {
                "dependencies",
                "dev-dependencies",
                "build-dependencies",
            } and isinstance(value, dict):
                for dependency, specification in value.items():
                    if isinstance(specification, dict) and "path" in specification:
                        errors.append(
                            f"{child_location}.{dependency} retains a local path"
                        )
            visit(value, child_location)

    visit(manifest, "")
    return errors


def check_archive(
    package_name: str,
    version: str,
    package_policy: PackageLegalPolicy,
    commit: str,
    tracked: set[str],
    directory: Path,
) -> list[str]:
    errors: list[str] = []
    archive_path = directory / f"{package_name}-{version}.crate"
    if not archive_path.is_file():
        return [f"missing package archive: {archive_path}"]

    prefix = PurePosixPath(f"{package_name}-{version}")
    with tarfile.open(archive_path, mode="r:gz") as archive:
        members = archive.getmembers()
        names = [member.name for member in members]
        if len(names) != len(set(names)):
            errors.append(f"{archive_path.name}: archive contains duplicate members")
        directory_name = f"crates/{package_name}"
        source_prefix = directory_name + "/"
        expected = {path.removeprefix(source_prefix) for path in tracked
                    if path.startswith(source_prefix) and "/fuzz/" not in path}
        manifest = tomllib.loads((ROOT / directory_name / "Cargo.toml").read_text("utf-8"))
        inherited = manifest["package"].get("readme") == {"workspace": True}
        if inherited:
            expected.add("README.md")
        expected.update({"Cargo.lock", "Cargo.toml.orig", ".cargo_vcs_info.json"})
        actual = {name.removeprefix(f"{prefix}/") for name in names}
        if expected != actual:
            errors.append(f"{archive_path.name}: unexpected or missing members {sorted(expected ^ actual)}")
        relative_members: set[PurePosixPath] = set()
        for member in members:
            member_path = PurePosixPath(member.name)
            if (member_path.is_absolute() or ".." in member_path.parts
                    or member_path.as_posix() != member.name or "\\" in member.name):
                errors.append(f"{archive_path.name}: unsafe archive path {member.name}")
                continue
            try:
                relative = member_path.relative_to(prefix)
            except ValueError:
                errors.append(
                    f"{archive_path.name}: member escapes package root: {member.name}"
                )
                continue
            if member.issym() or member.islnk():
                errors.append(
                    f"{archive_path.name}: archive contains a link: {member.name}"
                )
            elif not member.isfile():
                errors.append(
                    f"{archive_path.name}: unsupported archive member: {member.name}"
                )
            elif member.isfile():
                extracted = archive.extractfile(member)
                if extracted is None:
                    errors.append(
                        f"{archive_path.name}: cannot read archive member: {member.name}"
                    )
                else:
                    data = extracted.read()
                    errors.extend(
                        f"{archive_path.name}: {error}"
                        for error in content_policy_errors(relative, data)
                    )
                    if str(relative) not in {"Cargo.toml", "Cargo.lock", ".cargo_vcs_info.json"}:
                        original = "Cargo.toml" if str(relative) == "Cargo.toml.orig" else relative
                        source = f"crates/{package_name}/{original}"
                        if inherited and original == PurePosixPath("README.md"):
                            source = "README.md"  # workspace inheritance
                        if source not in tracked or (ROOT / source).read_bytes() != data:
                            errors.append(f"{archive_path.name}: unexpected or stale {relative}")
            relative_members.add(relative)

        root_legal_file_names = frozenset(
            relative.name
            for relative in relative_members
            if len(relative.parts) == 1
            and (
                relative.name.startswith("LICENSE")
                or relative.name in {"NOTICE", "THIRD_PARTY.md"}
            )
        )
        legal_files: dict[str, bytes] = {}
        for name in root_legal_file_names:
            member_name = (prefix / name).as_posix()
            extracted = archive.extractfile(member_name)
            if extracted is None:
                errors.append(
                    f"{archive_path.name}: legal member is not a regular file: {name}"
                )
            else:
                legal_files[name] = extracted.read()
        errors.extend(
            f"{archive_path.name}: {error}"
            for error in legal_content_errors(package_name, legal_files)
        )

        notices = {"NOTICE": legal_files["NOTICE"]} if "NOTICE" in legal_files else {}
        errors.extend(
            f"{archive_path.name}: {error}"
            for error in notice_errors(notices, {path.as_posix() for path in relative_members})
        )

        if (
            package_name == "emuella-j2k-python"
            and PurePosixPath("pyproject.toml") not in relative_members
        ):
            errors.append(f"{archive_path.name}: Python package omits pyproject.toml")

        normalized_name = (prefix / "Cargo.toml").as_posix()
        try:
            normalized = tomllib.loads(archive_text(archive, normalized_name))
        except (
            KeyError,
            UnicodeDecodeError,
            tomllib.TOMLDecodeError,
            ValueError,
        ) as error:
            errors.append(
                f"{archive_path.name}: cannot read normalized Cargo.toml: {error}"
            )
        else:
            package = normalized.get("package", {})
            if package.get("name") != package_name or package.get("version") != version:
                errors.append(f"{archive_path.name}: wrong package identity")
            if package_name in release.RUST:
                for key in ("rust-version", "homepage", "repository", "readme"):
                    if package.get(key) != WORKSPACE["package"][key]:
                        errors.append(f"{archive_path.name}: wrong normalised {key}")
                for key in ("description", "documentation"):
                    if package.get(key) != manifest["package"].get(key):
                        errors.append(f"{archive_path.name}: wrong normalised {key}")
                try:
                    readme = archive_text(archive, (prefix / "README.md").as_posix())
                    prose, _ = prose_and_examples(readme, strict=False)
                    source = "README.md" if inherited else source_prefix + "README.md"
                    check_references(ROOT, source, prose, public_prefix=SAME_REPO)
                except (KeyError, ValueError, DocumentationError) as error:
                    errors.append(f"{archive_path.name}: invalid README: {error}")
            if package_name == "emuella-j2k-test-support" and package.get("publish") is not False:
                errors.append(f"{archive_path.name}: test support is publishable")
            packaged_license = package.get("license")
            if packaged_license != package_policy.license_expression:
                errors.append(
                    f"{archive_path.name}: packaged licence {packaged_license!r} does not "
                    f"match {package_policy.license_expression!r}"
                )
            errors.extend(
                f"{archive_path.name}: {error}"
                for error in dependency_path_errors(normalized)
            )

        vcs_member = prefix / ".cargo_vcs_info.json"
        try:
            vcs = json.loads(archive_text(archive, vcs_member.as_posix()))
            git = vcs["git"]
            if (git["sha1"] != commit or git.get("dirty", False) is not False
                    or vcs["path_in_vcs"] != f"crates/{package_name}"):
                errors.append(f"{archive_path.name}: stale, dirty or misplaced source, expected {commit}")
        except (KeyError, TypeError, ValueError) as error:
            errors.append(f"{archive_path.name}: invalid VCS metadata: {error}")
    return errors


def main() -> int:
    if len(sys.argv) > 2:
        print("usage: check-package-contents.py [PACKAGE_DIRECTORY]", file=sys.stderr)
        return 2
    directory = (Path(sys.argv[1]).resolve() if len(sys.argv) == 2
                 else release.target_directory() / "package")
    errors: list[str] = []
    commit = release.revision()
    tracked = set(release.answer(["git", "ls-files", "-z"], cwd=ROOT).split("\0"))
    workspace_names = workspace_package_names()
    policy_names = set(PACKAGE_POLICY)
    if workspace_names != policy_names:
        missing = workspace_names - policy_names
        stale = policy_names - workspace_names
        if missing:
            errors.append(f"package policy is missing: {', '.join(sorted(missing))}")
        if stale:
            errors.append(
                f"package policy has stale entries: {', '.join(sorted(stale))}"
            )

    version = package_version()
    expected_archives = {
        directory / f"{package_name}-{version}.crate"
        for package_name in policy_names
    }
    actual_archives = set(directory.glob("*.crate"))
    unexpected_archives = actual_archives - expected_archives
    if unexpected_archives:
        errors.append(
            "unexpected package archives: "
            + ", ".join(sorted(archive.name for archive in unexpected_archives))
        )

    for package_name, package_policy in sorted(PACKAGE_POLICY.items()):
        errors.extend(check_archive(package_name, version, package_policy, commit, tracked, directory))

    if errors:
        print("package-content check failed:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1
    print(f"package-content check passed: {len(PACKAGE_POLICY)} archives")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
