"""Build and reuse the Layer 2 CLI from exact Git objects."""

from __future__ import annotations

import dataclasses
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib


SPEC = importlib.util.spec_from_file_location(
    "committed_tree", Path(__file__).with_name("check-committed-tree.py")
)
assert SPEC is not None and SPEC.loader is not None
git_tree = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = git_tree
SPEC.loader.exec_module(git_tree)

BuildError = git_tree.CheckError
BINARY = "emuella-j2k"
LOCK = "testdata.lock.toml"


@dataclasses.dataclass(frozen=True)
class Source:
    root: Path
    commit: str
    tree: str

    def check(self) -> tuple[dict[str, git_tree.Entry], str]:
        entries = git_tree.tree_entries(self.root, self.tree)
        for path in (LOCK, "Cargo.lock", "rust-toolchain.toml"):
            if path not in entries or entries[path].mode == "040000":
                raise BuildError(f"missing committed {path} in {self.root}")
        algorithm = (
            git_tree.git(self.root, "rev-parse", "--show-object-format")
            .decode()
            .strip()
        )
        git_tree.check_checkout(self.root, (self.commit, self.tree), entries, algorithm)
        return entries, algorithm

    @classmethod
    def read(cls, root: Path) -> Source:
        top = git_tree.git(root, "rev-parse", "--show-toplevel")
        if Path(os.fsdecode(top).strip()).resolve() != root:
            raise BuildError(f"expected a checkout root: {root}")
        return cls(root, *git_tree.identity(root))


@dataclasses.dataclass(frozen=True)
class Build:
    runner: Source
    codec: Source
    path: Path
    sha256: str
    recipe: dict

    def verify_sources(self) -> None:
        self.runner.check()
        if self.runner != self.codec:
            self.codec.check()


def build_environment(source: Source) -> dict[str, str]:
    # Inherit no flags, profile overrides, wrappers or build directories.
    env = {key: os.environ[key] for key in ("HOME", "TMPDIR") if key in os.environ}
    # Resolve relative tool search paths once, before entering the export.
    env["PATH"] = os.pathsep.join(os.path.abspath(p) for p in os.get_exec_path())
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        if key in os.environ:
            env[key] = str(Path(os.environ[key]).expanduser().resolve())
    with (source.root / "rust-toolchain.toml").open("rb") as stream:
        env["RUSTUP_TOOLCHAIN"] = tomllib.load(stream)["toolchain"]["channel"]
    return env


def reject_config(directory: Path, env: dict[str, str]) -> None:
    # Cargo searches upwards from its working directory, then in CARGO_HOME.
    home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    for parent in [
        home,
        *(path / ".cargo" for path in (directory, *directory.parents)),
    ]:
        for name in ("config.toml", "config"):
            if (parent / name).exists():
                raise BuildError(
                    f"Layer 2 build requires no Cargo configuration at {parent / name}"
                )


def recipe_for(codec: Source, runner: Source, env: dict[str, str]) -> dict:
    def version(tool: str) -> str:
        return subprocess.check_output([tool, "-vV"], env=env, text=True).strip()

    rustc = version("rustc")
    cargo = version("cargo")
    details = dict(line.split(": ", 1) for line in rustc.splitlines() if ": " in line)
    pin = env["RUSTUP_TOOLCHAIN"]
    if details["release"] != pin or not cargo.startswith(f"cargo {pin} "):
        raise BuildError("rustc or cargo does not match the committed toolchain pin")
    return {
        "codec": codec.commit,
        "tree": codec.tree,
        "runner": runner.commit,
        "rustc": rustc,
        "cargo": cargo,
        "target": details["host"],
        "features": "default",
        "command": [
            "cargo",
            "build",
            "--locked",
            "--profile",
            "dev",
            "--package",
            "emuella-j2k-cli",
            "--bin",
            BINARY,
        ],
    }


def encode(record: dict) -> bytes:
    return json.dumps(record, sort_keys=True).encode("utf-8")


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def compile_codec(
    codec: Source, recipe: dict, env: dict[str, str], destination: Path
) -> None:
    with tempfile.TemporaryDirectory(dir=destination.parent) as temporary:
        scratch = Path(temporary)
        source, target, result = (
            scratch / "source",
            scratch / "target",
            scratch / "result",
        )
        source.mkdir()
        entries, algorithm = codec.check()
        git_tree.export_tree(codec.root, source, entries, algorithm)
        reject_config(source, env)
        command = [
            *recipe["command"],
            "--target",
            recipe["target"],
            "--target-dir",
            target,
        ]
        subprocess.run(command, cwd=source, env=env, check=True)
        git_tree.check_files(source, entries, algorithm, exact=True)
        result.mkdir(mode=0o700)
        binary = result / BINARY
        (target / recipe["target"] / "debug" / BINARY).rename(binary)
        (result / "build.json").write_bytes(
            encode({"recipe": recipe, "sha256": digest(binary)})
        )
        # Publish the complete pair at once. If another runner won the race,
        # check its pair below just as we would on any later invocation.
        try:
            result.rename(destination)
        except OSError:
            if not destination.is_dir():
                raise


def prepare(runner_root: Path, codec_root: Path, cache: Path) -> Build:
    cache = cache.resolve()
    runner = Source.read(runner_root)
    runner.check()
    codec = runner
    if codec_root != runner_root:
        codec = Source.read(codec_root)
        codec.check()
        if (runner.root / LOCK).read_bytes() != (codec.root / LOCK).read_bytes():
            raise BuildError(
                "codec and runner must have identical committed testdata locks"
            )
    env = build_environment(codec)
    reject_config(cache, env)
    recipe = recipe_for(codec, runner, env)
    destination = cache / hashlib.sha256(encode(recipe)).hexdigest()
    if not destination.exists():
        cache.mkdir(mode=0o700, exist_ok=True, parents=True)
        compile_codec(codec, recipe, env, destination)
    binary = destination / BINARY
    record = destination / "build.json"
    if (
        destination.is_symlink()
        or binary.is_symlink()
        or record.is_symlink()
        or not binary.is_file()
        or not os.access(binary, os.X_OK)
        or not record.is_file()
    ):
        raise BuildError(f"invalid Layer 2 cache entry: {destination}")
    sha256 = digest(binary)
    if record.read_bytes() != encode({"recipe": recipe, "sha256": sha256}):
        raise BuildError(f"Layer 2 cache record or executable changed: {destination}")
    build = Build(runner, codec, binary, sha256, recipe)
    build.verify_sources()
    return build
