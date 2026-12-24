#!/usr/bin/env python3
"""Show which files of ours the installed OpenJPEG, OpenJPH and FFmpeg can read.

The command line encodes pictures that this script makes, and each program that is
installed decodes the files as a black box, within a time limit. The table says for
each whether it gave the samples that were encoded. For a file with loss it gives
the largest difference from them, which our own decoder's column has too.

The table is a report and not a test: another reader sets no expected value, and
one that refuses a file or differs does not fail the run. Only our own command line
does. It is no part of CI. Nothing of the other programs is kept unless --keep asks
for it, outside the repository, where their output has to stay.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WIDTH, HEIGHT = 98, 62


@dataclass(frozen=True)
class Plane:
    """The samples of one component, or of one component of one frame."""

    width: int
    height: int
    bits: int
    signed: bool
    samples: tuple[int, ...]


@dataclass(frozen=True)
class Case:
    """A file to make: from which planes, with which options, and how they lie."""

    name: str
    output: str
    planes: tuple[Plane, ...]
    options: tuple[str, ...] = ()
    lossy: bool = False
    # "grey", "rgb", "420", or "movie" for frames of three planes each.
    layout: str = "grey"


@dataclass(frozen=True)
class Reader:
    name: str
    program: str
    # The arguments that decode a file into a folder, or None for a file that the
    # program has no way to give the samples of.
    arguments: Callable[[Case, Path, Path], list[str] | None]
    # The planes of what it wrote there.
    load: Callable[[Case, Path], list[Plane]]


def plane(index: int, bits: int, signed: bool = False, scale: int = 1) -> Plane:
    """A slope with a texture that uses the whole range of the samples."""
    width, height = WIDTH // scale, HEIGHT // scale
    top = (1 << bits) - 1
    low = 1 << (bits - 1) if signed else 0
    samples = tuple(
        (x * top // (width - 1) + y * (index + 3) * top // 251 + ((x ^ y) & 7)) % (top + 1) - low
        for y in range(height)
        for x in range(width)
    )
    return Plane(width, height, bits, signed, samples)


def colours(bits: int = 8) -> tuple[Plane, ...]:
    return tuple(plane(index, bits) for index in range(3))


def cases() -> list[Case]:
    grey, rgb = (plane(0, 8),), colours()
    quarter = (plane(0, 8), plane(1, 8, scale=2), plane(2, 8, scale=2))
    movie = tuple(plane(index, 8) for index in range(9))
    separation = ("--separation", "1x1,2x2,2x2")
    fast = ("--coder", "high-throughput")
    # Half a sample value for each sub-band: an exponent of one more than its range.
    steps = ("--steps", ",".join(["9:0", *["10:0,10:0,11:0"] * 5]))
    return [
        Case("Part 1, grey", "grey.j2k", grey),
        Case("Part 1, colours", "colours.jp2", rgb, layout="rgb"),
        Case("Part 1, 16 bits", "grey-16.jp2", (plane(0, 16),)),
        Case("Part 1, 12 bits with a sign", "signed.j2k", (plane(0, 12, signed=True),)),
        Case("Part 1, 4:2:0", "quarter.j2k", quarter, separation, layout="420"),
        Case("Part 1, tiles, layers and markers", "tiles.jp2", rgb,
             ("--tile-size", "64x40", "--passes", "8,all", "--progression", "rpcl",
              "--precincts", "32x32", "--tile-parts", "resolution", "--sop", "--eph", "--tlm",
              "--plt"), layout="rgb"),
        Case("Part 1, every coding style", "styles.j2k", grey,
             ("--style", "bypass,reset,terminate,causal,predictable,segmentation")),
        Case("Part 1, progression volumes", "volumes.j2k", rgb,
             ("--volume", "rlcp,resolutions=0-2", "--volume", "cprl,resolutions=3-5"),
             layout="rgb"),
        Case("Part 1, region of interest", "region.j2k", grey, ("--roi", "20,10,30,20")),
        Case("Part 1, with loss", "loss.jp2", rgb, ("--step", "0.5"), lossy=True, layout="rgb"),
        Case("Part 15, grey", "grey.jhc", grey),
        Case("Part 15, colours", "colours.jph", rgb, layout="rgb"),
        Case("Part 15, 16 bits", "grey-16.jph", (plane(0, 16),)),
        Case("Part 15, 4:2:0", "quarter.jhc", quarter, separation, layout="420"),
        Case("Part 15, tiles and markers", "tiles.jhc", rgb,
             ("--tile-size", "64x40", "--progression", "rpcl", "--precincts", "32x32", "--tlm"),
             layout="rgb"),
        Case("Part 15, refinement passes", "refinement.jhc", grey,
             ("--ht-passes", "refinement")),
        Case("Part 15, with loss", "loss.jph", rgb, ("--step", "0.5"), lossy=True, layout="rgb"),
        Case("Part 15, with loss, a step each", "steps.jph", rgb, steps, lossy=True,
             layout="rgb"),
        Case("Part 15, mixed coders", "mixed.jhc", grey, ("--coder", "mixed")),
        Case("Part 2, first layer for a JP2 reader", "baseline.jpx", rgb, ("--baseline",),
             layout="rgb"),
        Case("Part 3, movie", "movie.mj2", movie, ("--frame-rate", "25"), layout="movie"),
        Case("Part 3, movie of Part 15", "movie-15.mj2", movie, ("--frame-rate", "25", *fast),
             layout="movie"),
    ]


def pgx(source: Plane) -> bytes:
    size = (source.bits + 7) // 8
    header = f"PG ML {'-' if source.signed else '+'} {source.bits} {source.width} {source.height}\n"
    mask = (1 << (8 * size)) - 1
    return header.encode() + b"".join(
        (sample & mask).to_bytes(size, "big") for sample in source.samples
    )


def read_pgx(path: Path) -> Plane:
    header, _, data = path.read_bytes().partition(b"\n")
    match = re.fullmatch(rb"PG\s+(ML|LM)\s*([+-]?)\s*(\d+)\s+(\d+)\s+(\d+)\s*", header)
    if match is None:
        raise ValueError("not a PGX file")
    signed = match[2] == b"-"
    bits, width, height = (int(value) for value in match.groups()[2:])
    samples = integers(data, (bits + 7) // 8, "big" if match[1] == b"ML" else "little", signed)
    return checked(width, height, bits, signed, samples)


def integers(data: bytes, size: int, order: str, signed: bool = False) -> tuple[int, ...]:
    return tuple(
        int.from_bytes(data[at : at + size], order, signed=signed)
        for at in range(0, len(data), size)
    )


def checked(width: int, height: int, bits: int, signed: bool, samples: tuple[int, ...]) -> Plane:
    if len(samples) != width * height:
        raise ValueError(f"{len(samples)} samples for a size of {width}x{height}")
    return Plane(width, height, bits, signed, samples)


def pnm(planes: tuple[Plane, ...]) -> bytes:
    size = (planes[0].bits + 7) // 8
    kind = "P6" if len(planes) == 3 else "P5"
    header = f"{kind}\n{planes[0].width} {planes[0].height}\n{(1 << planes[0].bits) - 1}\n"
    return header.encode() + b"".join(
        sample.to_bytes(size, "big")
        for pixel in zip(*(source.samples for source in planes), strict=True)
        for sample in pixel
    )


def read_pnm(path: Path) -> list[Plane]:
    data = path.read_bytes()
    match = re.match(rb"P([56])\s+(?:#[^\n]*\n\s*)*(\d+)\s+(\d+)\s+(\d+)\s", data)
    if match is None:
        raise ValueError("not a PGM or PPM file")
    count = 3 if match[1] == b"6" else 1
    width, height, top = (int(value) for value in match.groups()[1:])
    bits = top.bit_length()
    samples = integers(data[match.end() :], (bits + 7) // 8, "big")
    return [checked(width, height, bits, False, samples[index::count]) for index in range(count)]


def read_raw(case: Case, path: Path, order: str) -> list[Plane]:
    """Samples without a header, whose geometry the case tells."""
    size = (case.planes[0].bits + 7) // 8
    samples = integers(path.read_bytes(), size, order)
    groups = [case.planes[at : at + 3] for at in range(0, len(case.planes), 3)]
    result, at = [], 0
    for group in groups:
        count = sum(len(source.samples) for source in group)
        taken, at = samples[at : at + count], at + count
        start = 0
        for index, source in enumerate(group):
            if case.layout in ("rgb", "movie"):
                part = taken[index :: len(group)]
            else:
                part = taken[start : start + len(source.samples)]
                start += len(source.samples)
            result.append(checked(source.width, source.height, source.bits, False, part))
    if at != len(samples):
        raise ValueError(f"{len(samples)} samples in place of {at}")
    return result


def ours(case: Case, source: Path, folder: Path) -> list[str]:
    if case.layout == "movie":
        return ["decode", "--track", "1", "--frame", "all", str(source), str(folder / "out.ppm")]
    # Of a JPX file, a JP2 reader sees the first layer.
    layer = ["--layer", "0"] if source.suffix == ".jpx" else ["--components", "all"]
    kind = "ppm" if layer[0] == "--layer" else "pgx"
    return ["decode", *layer, str(source), str(folder / f"out.{kind}")]


def load_ours(case: Case, folder: Path) -> list[Plane]:
    if case.layout == "movie":
        frames = range(len(case.planes) // 3)
        return [each for frame in frames for each in read_pnm(folder / f"out_{frame}.ppm")]
    if (folder / "out.ppm").exists():
        return read_pnm(folder / "out.ppm")
    return load_pgx(case, folder)


def load_pgx(case: Case, folder: Path) -> list[Plane]:
    if len(case.planes) == 1 and (folder / "out.pgx").exists():
        return [read_pgx(folder / "out.pgx")]
    return [read_pgx(folder / f"out_{index}.pgx") for index in range(len(case.planes))]


def openjpeg(case: Case, source: Path, folder: Path) -> list[str] | None:
    # The program takes smaller second and third components for colour differences,
    # and writes red, green and blue of one size instead.
    if case.layout in ("420", "movie"):
        return None
    return ["-i", str(source), "-o", str(folder / "out.pgx")]


def openjph(case: Case, source: Path, folder: Path) -> list[str] | None:
    if case.layout == "movie" or case.planes[0].signed:
        return None
    suffix = {"grey": "pgm", "rgb": "ppm", "420": "yuv"}[case.layout]
    return ["-i", str(source), "-o", str(folder / f"out.{suffix}")]


def load_openjph(case: Case, folder: Path) -> list[Plane]:
    if case.layout == "420":
        return read_raw(case, folder / "out.yuv", "little")
    return read_pnm(folder / ("out.pgm" if case.layout == "grey" else "out.ppm"))


def ffmpeg(case: Case, source: Path, folder: Path) -> list[str] | None:
    if case.planes[0].signed:
        return None
    bits = case.planes[0].bits
    form = {"grey": "gray" if bits == 8 else "gray16be", "rgb": "rgb24", "420": "yuv420p",
            "movie": "rgb24"}[case.layout]
    demuxer = "mov" if case.layout == "movie" else "image2"
    return ["-nostdin", "-v", "error", "-f", demuxer, "-c:v", "jpeg2000", "-i", str(source),
            "-pix_fmt", form, "-f", "rawvideo", str(folder / "out.raw")]


READERS = (
    Reader("OpenJPEG", "opj_decompress", openjpeg, load_pgx),
    Reader("OpenJPH", "ojph_expand", openjph, load_openjph),
    Reader("FFmpeg", "ffmpeg", ffmpeg,
           lambda case, folder: read_raw(case, folder / "out.raw", "big")),
)


def difference(case: Case, planes: list[Plane]) -> str:
    """Compare what a reader gave with the samples that were encoded."""
    if [(each.width, each.height) for each in planes] != [
        (each.width, each.height) for each in case.planes
    ]:
        return "other size"
    most = max(
        abs(found - wanted)
        for each, source in zip(planes, case.planes, strict=True)
        for found, wanted in zip(each.samples, source.samples, strict=True)
    )
    if most == 0:
        return "same samples"
    return f"within {most}" if case.lossy else f"DIFFERS by {most}"


def outcome(program: str, reader: Reader, case: Case, source: Path, folder: Path,
            seconds: float) -> str:
    """Run a reader over one file, and say in our words how that went."""
    arguments = reader.arguments(case, source, folder)
    if arguments is None:
        return "not tried"
    folder.mkdir(parents=True)
    with (folder / "log.txt").open("wb") as log:
        try:
            status = subprocess.run([program, *arguments], cwd=folder, stdin=subprocess.DEVNULL,
                                    stdout=log, stderr=log, timeout=seconds, check=False).returncode
        except subprocess.TimeoutExpired:
            return "timed out"
    if status < 0:
        return "crashed"
    if status:
        return "refused"
    try:
        return difference(case, reader.load(case, folder))
    except FileNotFoundError:
        return "no output"
    except ValueError:
        return "other output"


def make(program: str, case: Case, folder: Path) -> Path:
    """Write the pictures of a case, and encode them with our command line."""
    folder.mkdir(parents=True)
    if case.layout in ("rgb", "movie"):
        pictures = [(f"in-{at}.ppm", pnm(case.planes[at : at + 3]))
                    for at in range(0, len(case.planes), 3)]
    elif case.layout == "grey" and not case.planes[0].signed:
        pictures = [("in-0.pgm", pnm(case.planes))]
    else:
        pictures = [(f"in-{at}.pgx", pgx(source)) for at, source in enumerate(case.planes)]
    for name, content in pictures:
        (folder / name).write_bytes(content)
    subprocess.run([program, "encode", *case.options, *(name for name, _ in pictures), case.output],
                   cwd=folder, stdin=subprocess.DEVNULL, check=True)
    return folder / case.output


def table(rows: list[list[str]]) -> str:
    widths = [max(map(len, column)) for column in zip(*rows, strict=True)]
    lines = ["  ".join(cell.ljust(width) for cell, width in zip(row, widths, strict=True)).rstrip()
             for row in rows]
    return "\n".join([lines[0], "  ".join("-" * width for width in widths), *lines[1:]])


def survey(program: str, place: Path, seconds: float) -> tuple[str, list[str]]:
    """Make every file and have every reader read it: the table, and our own failures."""
    mine = Reader("Emuella", program, ours, load_ours)
    found = {reader.name: shutil.which(reader.program) for reader in READERS}
    rows = [["File", mine.name, *found]]
    failures = []
    for number, case in enumerate(cases()):
        folder = place / f"{number:02}"
        source = make(program, case, folder)
        own = outcome(program, mine, case, source, folder / mine.name, seconds)
        if own != "same samples" and not (case.lossy and own.startswith("within ")):
            failures.append(f"{case.name}: {own}")
        row = [case.name, own]
        for reader in READERS:
            path = found[reader.name]
            row.append("not installed" if path is None else
                       outcome(path, reader, case, source, folder / reader.name, seconds))
        rows.append(row)
    return table(rows), failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--emuella", type=Path, default=ROOT / "target/release/emuella-j2k",
                        help="our command line; that of `cargo build --release` by default")
    parser.add_argument("--timeout", type=float, default=60, help="seconds for each file")
    parser.add_argument("--keep", type=Path, metavar="DIRECTORY",
                        help="keep every file in this new directory, outside the repository")
    options = parser.parse_args()
    program = shutil.which(options.emuella.resolve())
    if program is None:
        parser.error(f"{options.emuella} is not there; run "
                     "`cargo build --release --locked -p emuella-j2k-cli`")
    if options.keep and options.keep.resolve().is_relative_to(ROOT):
        parser.error("--keep needs a directory outside the repository")
    try:
        with tempfile.TemporaryDirectory(prefix="emuella-interoperability-") as temporary:
            place = options.keep.resolve() if options.keep else Path(temporary)
            if options.keep:
                place.mkdir(parents=True)
            text, failures = survey(program, place, options.timeout)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"interoperability run failed: {error}", file=sys.stderr)
        return 1
    print(text)
    for failure in failures:
        print(f"our own command line fails: {failure}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
