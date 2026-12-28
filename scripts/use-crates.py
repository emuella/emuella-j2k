#!/usr/bin/env python3
"""Use the archives of the Rust libraries, `.crate` files, from a clean place.

Run `cargo package --workspace --locked` first. This script unpacks what that left
and puts it where Cargo looks for crates.io, with no network. Outside the
repository, it builds and runs the three application README programs, the
example in `docs/getting-started.md` and a feature matrix. Nothing is published.
"""

from __future__ import annotations

import json
import os
import re
import sys
import tarfile
import tomllib
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
from documentation_checks import prose_and_examples  # noqa: E402
from public_tree_policy import sha256_bytes  # noqa: E402

GUIDE = release.ROOT / "docs/getting-started.md"
APPLICATIONS = ("emuella-j2k", "emuella-jpip", "emuella-jpip-http")
CONFIGURATION = """\
[source.crates-io]
replace-with = "unpacked"

[source.unpacked]
directory = "crates"

[net]
offline = true
"""
OTHER_PROGRAM = """\
use emuella_j2k::{decode, encode_htj2k, ColorModel, ComponentLayout, DecodeMode,
    DecodeOptions, Htj2kEncodeOptions, ImageData, ImageInfo, ImageView, SampleFormat};
use emuella_jpip::{Query, QueryLimits};

fn main() -> Result<(), emuella_j2k::J2kError> {
    let samples: Vec<u8> = (0..61 * 47).map(|index| (index * 7 % 251) as u8).collect();
    let info = ImageInfo::new(61, 47, 1, SampleFormat::U8,
        ColorModel::Grayscale, ComponentLayout::Interleaved)?;
    let image = ImageView::Interleaved { info: &info, samples: &samples, stride_bytes: 61 };
    let result = encode_htj2k(image, &Htj2kEncodeOptions::default());
    if cfg!(feature = "default") {
        let options = DecodeOptions::default()
            .with_mode(DecodeMode::Components)
            .with_target_layout(ComponentLayout::Interleaved);
        let encoded = result?;
        assert_eq!(decode(&encoded, &options)?.data, ImageData::Interleaved(samples));
        std::fs::write("sample.j2k", encoded).expect("write the README inspection input");
    } else {
        assert!(matches!(result, Err(emuella_j2k::J2kError::Unsupported {
            feature: emuella_j2k::UnsupportedFeature::EntropyCoder, ..
        })));
    }

    let query = Query::parse("target=picture&len=2000", &QueryLimits::default())
        .expect("a query");
    assert_eq!((query.target.as_deref(), query.len), (Some("picture"), Some(2000)));
    #[cfg(feature = "http")]
    {
        use emuella_jpip_http::{Client, ClientOptions, ServerOptions};
        let client = Client::new("http://127.0.0.1/image", ClientOptions::default()).unwrap();
        assert!(client.image_size().is_none());
        let _server = ServerOptions::default();
    }
    Ok(())
}
"""


def unpack(archives: Path, version: str, crates: Path) -> int:
    """Unpack the archive of each package into a directory that Cargo can read."""
    for name in release.RUST:
        archive = archives / f"{name}-{version}.crate"
        if not archive.is_file():
            raise release.ReleaseError(
                f"{archive.name} is missing: run `cargo package --workspace --locked` first"
            )
        with tarfile.open(archive, mode="r:gz") as opened:
            opened.extractall(crates, filter="data")
        checksum = {"files": {}, "package": sha256_bytes(archive.read_bytes())}
        (crates / f"{name}-{version}/.cargo-checksum.json").write_text(json.dumps(checksum))
    return len(release.RUST)


def readme_project(name: str, version: str, text: str) -> tuple[str, str]:
    """Use exactly the dependencies and program shown to a first-time caller."""
    dependencies = re.findall(r"^```toml\n(.+?)\n```$", text, re.MULTILINE | re.DOTALL)
    expected = APPLICATIONS if name == "emuella-jpip-http" else (name,)
    if len(dependencies) != 1 or tomllib.loads(dependencies[0]) != {
        package: f"={version}" for package in expected
    }:
        raise release.ReleaseError(f"{name}: unexpected README dependencies")
    examples = prose_and_examples(text, strict=False)[1]
    kind = "rust,no_run" if name == "emuella-j2k" else "rust"
    if len(examples) != 1 or examples[0][0] != kind:
        raise release.ReleaseError(f"{name}: expected one {kind} README example")
    manifest = (f'[package]\nname = "{name}-example"\nversion = "0.0.0"\nedition = "2024"\n'
                f'\n[dependencies]\n{dependencies[0]}\n')
    return manifest, examples[0][1]


def write_consumer(place: Path, version: str) -> None:
    [(_, guide)] = prose_and_examples(GUIDE.read_text(encoding="utf-8"), strict=True)[1]
    files = {
        ".cargo/config.toml": CONFIGURATION,
        "Cargo.toml": f"""\
[package]
name = "consumer"
version = "0.0.0"
edition = "2024"

[dependencies]
emuella-j2k = {{ version = "={version}", default-features = false }}
emuella-jpip = {{ version = "={version}", default-features = false }}
emuella-jpip-http = {{ version = "={version}", optional = true }}

[features]
default = ["emuella-j2k/default", "emuella-jpip/default"]
http = ["dep:emuella-jpip-http"]
parallel = ["emuella-j2k/parallel"]
simd = ["emuella-j2k/simd"]
""",
        "src/bin/guide.rs": guide,
        "src/bin/other.rs": OTHER_PROGRAM,
    }
    for name in APPLICATIONS:
        readme = place / "crates" / f"{name}-{version}" / "README.md"
        manifest, program = readme_project(name, version, readme.read_text(encoding="utf-8"))
        files[f"{name}/Cargo.toml"] = manifest
        files[f"{name}/src/main.rs"] = program
    for name, content in files.items():
        path = place / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")


def environment(place: Path, version: str) -> dict[str, str]:
    """A clean one, with this repository's toolchain and an empty home for Cargo."""
    kept = {name: os.environ[name] for name in ("RUSTUP_HOME",) if name in os.environ}
    return release.clean_environment() | kept | {
        "CARGO_HOME": str(place / "home"),
        "RUSTUP_TOOLCHAIN": version,
        "CARGO_TARGET_DIR": str(place / "target" / version),
    }


def make(chosen: Path | None) -> None:
    archives = chosen or release.target_directory() / "package"
    release.run([sys.executable, Path(__file__).with_name("check-package-contents.py"), archives])
    manifest = tomllib.loads((release.ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    version = manifest["workspace"]["package"]["version"]
    floor = manifest["workspace"]["package"]["rust-version"]
    pin = tomllib.loads((release.ROOT / "rust-toolchain.toml").read_text("utf-8"))["toolchain"]["channel"]
    with release.clean_place() as place:
        # Parallel builds need the locked Rayon closure from the download cache.
        crates = place / "crates"
        release.run(["cargo", "vendor", "--offline", "--locked", "--versioned-dirs", crates],
                    cwd=release.ROOT)
        count = unpack(archives, version, crates)
        write_consumer(place, version)
        for toolchain in dict.fromkeys([floor, pin]):
            options = {"cwd": place, "env": environment(place, toolchain)}
            compiler = release.answer(["rustc", "--version"], **options)
            if compiler.split()[1] != toolchain:
                raise release.ReleaseError(f"expected Rust {toolchain}, found {compiler}")
            print(compiler)
            release.run(["cargo", "generate-lockfile", "--offline"], **options)
            release.run(["cargo", "run", "--frozen", "--bin", "guide"], **options)
            for features in ([], ["--no-default-features"], ["--features", "parallel,simd,http"]):
                release.run(["cargo", "tree", "--frozen", "-f", "{p} [{f}]", *features], **options)
                release.run(["cargo", "run", "--frozen", "--bin", "other", *features], **options)
            for name in APPLICATIONS:
                manifest_path = ["--manifest-path", f"{name}/Cargo.toml"]
                extra = ["--", "sample.j2k"] if name == "emuella-j2k" else []
                release.run(["cargo", "generate-lockfile", "--offline", *manifest_path], **options)
                release.run(["cargo", "run", "--frozen", *manifest_path, *extra], **options)
    print(f"Rust crates: {count} application and dependency archives, guide, feature and README examples passed")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__, "PACKAGE_DIRECTORY"))
