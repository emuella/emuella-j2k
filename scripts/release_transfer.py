"""Check a pinned 0.1.0 selection and capture its registry requests in memory."""

from __future__ import annotations

import io
import json
import re
import struct
import tarfile
import tomllib
import zipfile
from datetime import UTC, datetime
from email import policy
from email.parser import BytesParser
from pathlib import Path

from package_legal_policy import PACKAGE_POLICY
from public_tree_policy import sha256_bytes
from release_bundle import RUST

VERSION = "0.1.0"
DIST = f"emuella_j2k-{VERSION}"
UPLOADS = {"cargo": "crates", "linux": "ubuntu-latest", "windows": "windows-latest"}
SELECTION = {
    "rust": [f"cargo/package/{name}-{VERSION}.crate" for name in RUST],
    "python": [
        f"linux/python/dist/{DIST}-cp310-abi3-manylinux_2_34_x86_64.whl",
        f"windows/python/dist/{DIST}-cp310-abi3-win_amd64.whl",
        f"linux/python/dist/{DIST}.tar.gz",
    ],
    "cli": [
        f"linux/cli/dist/emuella-j2k-{VERSION}-x86_64-unknown-linux-gnu.tar.gz",
        f"windows/cli/dist/emuella-j2k-{VERSION}-x86_64-pc-windows-msvc.zip",
    ],
    "c": [
        f"linux/c/dist/emuella-j2k-capi-{VERSION}-x86_64-unknown-linux-gnu.tar.gz",
        f"windows/c/dist/emuella-j2k-capi-{VERSION}-x86_64-pc-windows-msvc.zip",
    ],
}


def require(condition, message: str) -> None:
    if not condition:
        raise ValueError(message)


def unique_object(pairs: list) -> dict:
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate JSON key")
    return result


def canonical(data: dict) -> bytes:
    return json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def cargo_metadata(archive: bytes, *, commit: str | None = None) -> dict:
    """Map only the normalised Cargo forms qualified for this release."""
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as crate:
        names = crate.getnames()
        require(len(names) == len(set(names)) and names, "empty or duplicate crate contents")
        root = names[0].split("/")[0]

        def field(path: str) -> str:
            member = crate.getmember(f"{root}/{path}")
            require(member.isfile(), f"invalid {path} in {root}")
            return crate.extractfile(member).read().decode("utf-8")

        manifest = tomllib.loads(field("Cargo.toml"))
        package = manifest["package"]
        name = package["name"]
        require(name in RUST and package["version"] == VERSION and root == f"{name}-{VERSION}"
                and package["rust-version"] == "1.97.1" and "publish" not in package
                and package["license"] == PACKAGE_POLICY[name].license_expression,
                f"unexpected Cargo package: {root}")
        vcs = json.loads(field(".cargo_vcs_info.json"), object_pairs_hook=unique_object)
        if commit is not None:
            require(vcs["git"]["sha1"] == commit and vcs["git"].get("dirty", False) is False
                    and vcs["path_in_vcs"] == f"crates/{name}", f"stale crate: {root}")
        readme = package["readme"]
        require(readme is False or readme == "README.md", f"unexpected README: {root}")
        text = field(readme) if readme else None

    require(manifest.keys() <= {"package", "lib", "lints", "features", "test", "example",
                                "dependencies", "dev-dependencies"}, f"unsupported table: {root}")
    deps = []
    # Cargo serialises unqualified requirements with a caret, preserving precision.
    versions = {"rayon": "1.11.0", "sha2": "0.11.0", "proptest": "1.6"}
    for section, kind in (("dependencies", "normal"), ("dev-dependencies", "dev")):
        for dep, spec in sorted(manifest.get(section, {}).items()):
            require(spec.keys() <= {"version", "features", "optional", "default-features"}
                    and spec["version"] == (VERSION if dep in RUST else versions.get(dep)),
                    f"unsupported dependency: {name} -> {dep}")
            deps.append({
                "name": dep, "kind": kind, "version_req": "^" + spec["version"],
                "features": spec.get("features", []), "optional": spec.get("optional", False),
                "default_features": spec.get("default-features", True),
                "target": None, "registry": None,
            })
    return {
        "name": name, "vers": VERSION, "deps": deps, "features": manifest.get("features", {}),
        "authors": package.get("authors", []), "description": package["description"],
        "documentation": package.get("documentation"), "homepage": package["homepage"],
        "readme": text, "readme_file": readme or None, "keywords": package.get("keywords", []),
        "categories": package.get("categories", []), "license": package["license"],
        "license_file": package.get("license-file"), "repository": package["repository"],
        "badges": {}, "links": package.get("links"), "rust_version": package["rust-version"],
    }


def publish_body(metadata: dict, archive: bytes) -> bytes:
    data = canonical(metadata)
    return struct.pack("<I", len(data)) + data + struct.pack("<I", len(archive)) + archive


def request(metadata: dict, archive: bytes) -> tuple:
    body = publish_body(metadata, archive)
    return "PUT", "/api/v1/crates/new", {
        "Authorization": "dummy",
        "Content-Type": "application/octet-stream", "Content-Length": str(len(body)),
        "Accept": "application/json", "User-Agent": f"emuella-j2k/{VERSION} (offline rehearsal)",
    }, body


def capture(message: tuple, archive: bytes, metadata_digest: str) -> dict:
    """Receive the Cargo Registry Web API body independently of its encoder."""
    method, path, headers, body = message
    require(method == "PUT" and path == "/api/v1/crates/new"
            and headers["Authorization"] == "dummy" and headers["Accept"] == "application/json"
            and headers["Content-Type"] == "application/octet-stream"
            and headers["Content-Length"] == str(len(body)), "invalid offline request")
    stream = io.BytesIO(body)

    def part() -> bytes:
        size = stream.read(4)
        require(len(size) == 4, "missing length")
        length = int.from_bytes(size, "little")
        data = stream.read(length)
        require(len(data) == length and length, "incomplete request")
        return data

    raw = part()
    metadata = json.loads(raw, object_pairs_hook=unique_object)
    require(raw == canonical(metadata) and sha256_bytes(raw) == metadata_digest,
            "wrong registry metadata")
    payload = part()
    require(not stream.read(1) and payload == archive, "changed or trailing archive bytes")
    return {"name": metadata["name"], "version": metadata["vers"],
            "archive_sha256": sha256_bytes(payload), "metadata_sha256": metadata_digest,
            "body_sha256": sha256_bytes(body), "body_size": len(body)}


def remaining(files: dict, observed: dict, verified: dict) -> list[str]:
    """Require positive absence or a previously verified, reconciled prefix."""
    order = SELECTION["rust"]
    require(observed.keys() == set(order), "incomplete registry observations")
    require(verified.keys() == set(order[:len(verified)]), "out-of-order receipt")
    for path in order:
        if path in verified:
            require(observed[path] == verified[path] == files[path]["sha256"],
                    f"unreconciled receipt: {path}")
        else:
            require(observed[path] == "absent", f"occupied or uncertain version: {path}")
    return order[len(verified):]


def confirm(status: int, reply: bytes, name: str, index: str, download: str, expected: str) -> None:
    """A receipt needs a clean response and matching index and download checksums."""
    require(status == 200, "registry refusal or uncertain response")
    result = json.loads(reply, object_pairs_hook=unique_object)
    require(isinstance(result, dict) and result.keys() <= {"crate", "warnings"}
            and result.get("warnings") == {"invalid_categories": [], "invalid_badges": [],
                                           "other": []}, "ambiguous registry response or warnings")
    if "crate" in result:
        crate = result["crate"]
        require(isinstance(crate, dict) and crate.get("name") == name
                and crate.get("default_version", VERSION) == VERSION, "wrong registry identity")
    require(index == download == expected, "unconfirmed registry checksum")


def rehearse_cargo(data: dict, manifest: dict, observed: dict, verified: dict) -> list[dict]:
    files = manifest["files"]
    expected = manifest["cargo_metadata"]
    require(expected.keys() == set(SELECTION["rust"]), "unexpected Cargo metadata set")
    verified = verified.copy()
    captures = []
    for path in remaining(files, observed, verified):
        archive = data[path]
        metadata = cargo_metadata(archive, commit=manifest["commit"])
        require(path == f"cargo/package/{metadata['name']}-{VERSION}.crate", "wrong crate name")
        for dep in metadata["deps"]:
            if dep["name"] in RUST:
                require(f"cargo/package/{dep['name']}-{VERSION}.crate" in verified,
                        f"unverified dependency: {dep['name']}")
        # No transport, credential discovery, configurable destination or retries.
        record = capture(request(metadata, archive), archive, expected[path])
        checksum = record["archive_sha256"]
        reply = {"crate": {"name": record["name"], "default_version": record["version"]},
                 "warnings": {"invalid_categories": [], "invalid_badges": [], "other": []}}
        confirm(200, canonical(reply), metadata["name"], checksum, checksum, files[path]["sha256"])
        verified[path] = checksum
        captures.append(record)
    return captures


def inventory() -> tuple[set[str], dict[str, dict[str, str]]]:
    """List every expected upload file and each SHA256SUMS path translation."""
    sums = {
        "cargo/release-evidence/cargo/SHA256SUMS": {
            f"target/package/{name}-{VERSION}.crate": f"cargo/package/{name}-{VERSION}.crate"
            for name in PACKAGE_POLICY
        }
    }
    paths = {f"cargo/release-evidence/cargo/members/{name}-{VERSION}.crate.txt"
             for name in PACKAGE_POLICY}
    for i, system in enumerate(("linux", "windows")):
        for group in ("c", "cli", "python"):
            folder = f"{system}/{group}/"
            paths.add(folder + "tool-versions.txt")
            archives = [SELECTION[group][i]]
            if group == "python":
                platform = ("linux_x86_64", "win_amd64")[i]
                archives.extend([f"{folder}dist/{DIST}.tar.gz",
                                 f"{folder}rebuilt/{DIST}-cp310-abi3-{platform}.whl"])
                paths.update([folder + "sdist-members.txt", folder + "sdist-PKG-INFO.txt"])
                for wheel in ("wheel", "rebuilt-wheel"):
                    paths.add(f"{folder}installed-{wheel}.txt")
                    paths.update(f"{folder}{wheel}-{suffix}" for suffix in
                                 ("METADATA.txt", "members.txt", "runtime.json", "binary-SHA256SUMS"))
            else:
                paths.update([folder + "members-SHA256SUMS", f"{folder}{group}-runtime.json"])
                if group == "c":
                    paths.add(folder + "exports.txt")
            sums[folder + "SHA256SUMS"] = {path.removeprefix(folder): path for path in archives}
    paths.update(sums)
    for archives in sums.values():
        paths.update(archives.values())
    return paths, sums


def check_files(root: Path, files: dict, commit: str) -> dict[str, bytes]:
    expected, sums = inventory()
    require(files.keys() == expected, f"wrong upload inventory: {sorted(files.keys() ^ expected)}")
    data = {}

    def visit(folder: Path) -> None:
        require(not folder.is_symlink(), "upload directory is a link")
        for path in folder.iterdir():
            key = path.relative_to(root).as_posix()
            require(not path.is_symlink(), f"link in upload: {key}")
            if path.is_dir():
                require(any(name.startswith(key + "/") for name in expected), f"extra folder: {key}")
                visit(path)
                continue
            require(key in expected and path.is_file(), f"extra or irregular file: {key}")
            size = files[key]["size"]
            require(type(size) is int and size > 0 and path.stat().st_size == size,
                    f"wrong size: {key}")
            raw = path.read_bytes()
            require(files[key] == {"size": len(raw), "sha256": sha256_bytes(raw)},
                    f"wrong size or SHA-256: {key}")
            if key.endswith("/tool-versions.txt"):
                require(raw.splitlines()[0] == f"Source {commit}".encode(), f"stale build: {key}")
            data[key] = raw

    visit(root)
    require(data.keys() == expected, f"missing files: {sorted(expected - data.keys())}")
    for path, names in sums.items():
        lines = [f"{files[key]['sha256']}  {name}" for name, key in names.items()]
        require(sorted(data[path].decode().splitlines()) == sorted(lines), f"wrong hashes: {path}")
    return data


def check_python(data: dict) -> None:
    """Compare the selected files with the metadata checked by the packaging jobs."""
    linux, windows, source = SELECTION["python"]
    require(data[source] == data[f"windows/python/dist/{DIST}.tar.gz"], "different source archives")
    parser = BytesParser(policy=policy.default)
    for path in (linux, windows, source):
        folder, filename = path.split("/dist/")
        if path == source:
            with tarfile.open(fileobj=io.BytesIO(data[path]), mode="r:gz") as archive:
                info = archive.extractfile(f"{DIST}/PKG-INFO").read()
            evidence = "sdist-PKG-INFO.txt"
        else:
            with zipfile.ZipFile(io.BytesIO(data[path])) as wheel:
                info = wheel.read(f"{DIST}.dist-info/METADATA")
                tags = parser.parsebytes(wheel.read(f"{DIST}.dist-info/WHEEL")).get_all("Tag")
            require(tags == [filename[len(DIST) + 1:-4]], f"wrong ABI or platform: {path}")
            evidence = "wheel-METADATA.txt"
        require(info == data[f"{folder}/{evidence}"], f"stale metadata: {path}")
        metadata = parser.parsebytes(info)
        for field, value in (("Name", "emuella-j2k"), ("Version", VERSION),
                             ("Requires-Python", ">=3.10"), ("Requires-Dist", "numpy>=1.21.2")):
            require(metadata.get_all(field) == [value], f"wrong {field}: {path}")


def rehearse(root: Path, raw: bytes, digest: str, commit: str, tree: str) -> dict:
    require(sha256_bytes(raw) == digest, "wrong manifest SHA-256")
    manifest = json.loads(raw, object_pairs_hook=unique_object)
    require(manifest.keys() == {"commit", "tree", "version", "run_id", "attempt", "uploads",
                                "files", "selection", "cargo_metadata"}, "wrong manifest fields")
    require(all(re.fullmatch("[0-9a-f]{40}", value) for value in (commit, tree))
            and manifest["commit"] == commit and manifest["tree"] == tree
            and manifest["version"] == VERSION, "stale commit, tree or version")
    require(manifest["selection"] == SELECTION, "wrong paths or release order")
    uploads = manifest["uploads"]
    require(uploads.keys() == UPLOADS.keys(), "wrong upload set")
    for key, label in UPLOADS.items():
        upload = uploads[key]
        require(upload.keys() == {"id", "name", "digest", "size_in_bytes", "expires_at"}
                and upload["name"] == f"emuella-j2k-release-{label}-{commit}"
                and re.fullmatch("sha256:[0-9a-f]{64}", upload["digest"]), f"wrong upload: {key}")
        require(upload["expires_at"].endswith("Z")
                and datetime.fromisoformat(upload["expires_at"]) > datetime.now(UTC),
                f"expired upload: {key}")
        require(all(type(value) is int and value > 0 for value in
                    (manifest["run_id"], manifest["attempt"], upload["id"], upload["size_in_bytes"])),
                "invalid run or upload identity")
    require(len({item["id"] for item in uploads.values()}) == len(uploads), "duplicate upload ID")
    data = check_files(root, manifest["files"], commit)
    check_python(data)
    empty_registry = dict.fromkeys(SELECTION["rust"], "absent")
    return {
        "mode": "offline", "manifest_sha256": digest, "commit": commit, "tree": tree,
        "selection": SELECTION, "cargo": rehearse_cargo(data, manifest, empty_registry, {}),
    }
