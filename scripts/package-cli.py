#!/usr/bin/env python3
"""Build and inspect the archive of the command line, and use it from a clean place.

The unpacked program encodes pictures that this script makes, describes them and
decodes them, without the repository or the build in reach. Nothing is published.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

sys.dont_write_bytecode = True

import release_bundle as release  # noqa: E402
import release_runtime  # noqa: E402

PROGRAM = "emuella-j2k.exe" if release.WINDOWS else "emuella-j2k"
WIDTH, HEIGHT = 61, 47


def pictures() -> dict[str, tuple[int, bytes]]:
    """A name, the bits of a sample and the PNM file of each picture."""
    colours = bytes(
        value & 255
        for y in range(HEIGHT)
        for x in range(WIDTH)
        for value in (x * 4 + y, x * y, (x ^ y) * 3)
    )
    grey = b"".join(
        (((x * 977 + y * 1361) & 0xFFFF).to_bytes(2, "big"))
        for y in range(HEIGHT)
        for x in range(WIDTH)
    )
    size = f"{WIDTH} {HEIGHT}\n".encode()
    return {
        "colours.ppm": (8, b"P6\n" + size + b"255\n" + colours),
        "grey.pgm": (16, b"P5\n" + size + b"65535\n" + grey),
    }


def use(folder: Path, place: Path) -> int:
    """Encode, describe and decode each picture in each format."""
    environment = release.clean_environment()

    def program(*arguments: str) -> bytes:
        return release.run([folder / PROGRAM, *arguments], cwd=place, env=environment,
                           stdout=subprocess.PIPE).stdout

    count = 0
    for name, (bits, picture) in pictures().items():
        (place / name).write_bytes(picture)
        stem, suffix = name.split(".")
        for format_name in ("j2k", "jhc", "jp2", "jph"):
            encoded, png = f"{stem}.{format_name}", f"{stem}-{format_name}.png"
            back = f"{stem}-{format_name}.{suffix}"
            program("encode", name, encoded)
            described = json.loads(program("info", "--json", encoded))
            size = described["image"]["width"], described["image"]["height"]
            if (*size, described["components"][0]["precision"]) != (WIDTH, HEIGHT, bits):
                raise release.ReleaseError(f"info describes {encoded} wrongly")
            program("decode", encoded, back)
            program("decode", encoded, png)
            program("encode", png, f"again-{encoded}")
            program("decode", f"again-{encoded}", f"again-{back}")
            for result in (back, f"again-{back}"):
                if (place / result).read_bytes() != picture:
                    raise release.ReleaseError(f"{result} differs from {name}")
            count += 1
    # Existing destinations survive both an overwrite refusal and a decode error.
    destination = place / "result.ppm"
    destination.write_bytes(b"previous")
    damaged = place / "damaged.j2k"
    damaged.write_bytes(b"damaged")
    source = place / "colours.j2k"
    before = source.read_bytes()
    for arguments in (
        ["decode", source, destination],
        ["decode", "--force", damaged, destination],
        ["decode", damaged, place / "absent.ppm"],
        ["info", "--json", damaged],
        ["encode", "--force", "--format", "jp2", place / "colours.ppm", place / "colours.ppm"],
    ):
        failure = subprocess.run([folder / PROGRAM, *arguments], cwd=place, env=environment,
                                 capture_output=True, check=False)
        if failure.returncode != 2 or not failure.stderr or failure.stdout:
            raise release.ReleaseError(f"unexpected failure behaviour for {arguments[0]}")
        if (destination.read_bytes() != b"previous" or (place / "absent.ppm").exists()
                or source.read_bytes() != before or any(place.glob(".emuella-j2k-*.tmp"))
                or (place / "colours.ppm").read_bytes() != pictures()["colours.ppm"][1]):
            raise release.ReleaseError("failed command modified files or left temporary output")
    program("decode", "--force", source.name, destination.name)
    if destination.read_bytes() != pictures()["colours.ppm"][1]:
        raise release.ReleaseError("forced replacement did not produce the original samples")
    return count


def make(chosen: Path | None) -> None:
    evidence = release.evidence_directory(chosen, "cli")
    built = release.build("emuella-j2k-cli")
    contents = release.Contents(
        name=release.folder_name("emuella-j2k"),
        files=release.legal_files("emuella-j2k-cli") | {PROGRAM: (built / PROGRAM).read_bytes()},
        exceptions=frozenset({PROGRAM, release.RUST_NOTICES}),
        programs=frozenset({PROGRAM}),
    )
    archive = release.package(contents, evidence)
    with release.clean_place() as place:
        folder = release.unpack(archive, contents, place)
        release_runtime.inspect(folder / PROGRAM, evidence, "cli")
        count = use(folder, place)
    print(f"Command line: {archive.name} passed, with {count} files written and read back")


if __name__ == "__main__":
    raise SystemExit(release.main(make, __doc__))
