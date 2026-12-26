#!/usr/bin/env python3
"""Compare small JPX layers and composed pictures with authored sample maps."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

sys.dont_write_bytecode = True

from interop_probe import Probe, ProbeError, compare  # noqa: E402


# Planar unsigned eight-bit sRGB, with opacity last when present.
Planes = tuple[bytes, ...]
CANVAS = (32, 24)
PATCH = (16, 8)


def colours(seed: int, size: tuple[int, int]) -> Planes:
    w, h = size
    return tuple(
        bytes(
            (31 * x + 55 * y + 59 * c + 101 * seed + 3 * x * y) % 256
            for y in range(h)
            for x in range(w)
        )
        for c in range(3)
    )


BACKGROUND = colours(0, CANVAS)
OPAQUE = bytes([255]) * (32 * 24)
FOREGROUND = colours(1, PATCH)
OTHER = colours(2, PATCH)


def over(base, patch, at, size=PATCH, source=lambda x, y: (x, y), *, premultiplied=False):
    """Place the indicated source samples over an opaque picture, rounding to nearest."""
    result = [bytearray(plane) for plane in base[:3]]
    for y in range(min(size[1], 24 - at[1])):
        for x in range(min(size[0], 32 - at[0])):
            sx, sy = source(x, y)
            i = sy * 16 + sx
            j = (y + at[1]) * 32 + x + at[0]
            alpha = patch[3][i] if len(patch) == 4 else 255
            for c in range(3):
                top = patch[c][i] * (255 if premultiplied else alpha)
                result[c][j] = (top + (255 - alpha) * base[c][j] + 127) // 255
    return tuple(map(bytes, result)) + (OPAQUE,)


def instruction(at=(0, 0), *, crop=None, turn=0, flip=False, size=None, life=0, persist=True):
    return dict(
        offset=dict(x=at[0], y=at[1]),
        quarter_turns=turn,
        flipped=flip,
        crop=None if crop is None else dict(zip(("x", "y", "width", "height"), crop, strict=True)),
        size=None if size is None else dict(width=size[0], height=size[1]),
        life=life,
        persist=persist,
        next_use=0,
    )


@dataclass(frozen=True)
class Case:
    name: str
    options: str
    layers: tuple[Planes, ...]
    instructions: tuple[dict, ...]
    frames: tuple[Planes, ...]
    registration: tuple[tuple[int, ...], ...] = ()
    opacity_kind: int = 0
    repeats: int = 0

    def sources(self) -> tuple[Planes, ...]:
        if self.opacity_kind:
            # The second layer uses codestream 2 for RGB, then 1 for opacity.
            return BACKGROUND, self.layers[1][3:], self.layers[1][:3]
        if self.repeats:
            return BACKGROUND, FOREGROUND, OTHER
        return BACKGROUND, FOREGROUND


def cases():
    at = (8, 4)
    first = over(BACKGROUND, FOREGROUND, at)
    crop = (2, 1, 9, 5)
    placed = "--layer 0 --time 0 --layer 1 --at 8,4"
    # Each mapping is output to source in local coordinates. Scaling breaks
    # exact midpoint ties towards the earlier sample on each axis.
    geometry = (
        ("offset", placed, instruction(at), first),
        ("clip", "--layer 1 --at 25,19", instruction((25, 19)), over(BACKGROUND, FOREGROUND, (25, 19))),
        (
            "crop",
            placed + " --crop 2,1,9,5",
            instruction(at, crop=crop),
            over(BACKGROUND, FOREGROUND, at, (9, 5), lambda x, y: (x + 2, y + 1)),
        ),
        (
            "turn",
            placed + " --turn 90",
            instruction(at, turn=1),
            over(BACKGROUND, FOREGROUND, at, (8, 16), lambda x, y: (y, 7 - x)),
        ),
        (
            "crop-turn-flip",
            placed + " --crop 2,1,9,5 --turn 90,flip",
            instruction(at, crop=crop, turn=1, flip=True),
            over(BACKGROUND, FOREGROUND, at, (5, 9), lambda x, y: (y + 2, x + 1)),
        ),
        (
            "scale",
            placed + " --scale 24x16",
            instruction(at, size=(24, 16)),
            over(BACKGROUND, FOREGROUND, at, (24, 16), lambda x, y: ((4 * x + 1) // 6, y // 2)),
        ),
    )
    for name, options, step, frame in geometry:
        yield Case(name, options, (BACKGROUND, FOREGROUND), (instruction(), step), (frame,))

    for name in ("binary", "straight", "premultiplied"):
        levels = (0, 255) if name == "binary" else (0, 1, 85, 127, 192, 254, 255)
        alpha = bytes(levels[(x + 3 * y) % len(levels)] for y in range(8) for x in range(16))
        premul = name == "premultiplied"
        rgb = FOREGROUND
        if premul:
            rgb = tuple(bytes((v * a + 127) // 255 for v, a in zip(p, alpha, strict=True)) for p in rgb)
        patch = rgb + (alpha,)
        kind = "premultiplied-opacity" if premul else "opacity"
        yield Case(
            name,
            "--layer 0 --codestreams 0 --layer 1 --at 8,4 --codestreams 2,1 "
            f"--color srgb --channels 0=color:1,1=color:2,2=color:3,3={kind}",
            (BACKGROUND, patch),
            (instruction(), instruction(at)),
            (over(BACKGROUND, patch, at, premultiplied=premul),),
            registration=((0,), (2, 1)),
            opacity_kind=2 if premul else 1,
        )

    # Frame 2 restores frame 0, then draws the same codestream at a new location.
    yield Case(
        "timed",
        "--repeat 2 --layer 0 --time 0 --codestreams 0 "
        "--layer 1 --at 8,4 --time 120 --codestreams 1 "
        "--layer 2 --at 7,8 --time 70 --keep off --codestreams 2 "
        "--layer 3 --at 11,14 --time 150 --codestreams 1",
        (BACKGROUND, FOREGROUND, OTHER, FOREGROUND),
        (
            instruction(),
            instruction(at, life=120),
            instruction((7, 8), life=70, persist=False),
            instruction((11, 14), life=150),
        ),
        (first, over(first, OTHER, (7, 8)), over(first, FOREGROUND, (11, 14))),
        registration=((0,), (1,), (2,), (1,)),
        repeats=2,
    )


def require(ok: bool, what: str):
    if not ok:
        raise ProbeError(what)


def check_composition(case: Case, comp: dict):
    require(
        (comp["width"], comp["height"]) == CANVAS and comp["repeats"] == case.repeats,
        "canvas or repeat count",
    )
    steps = []
    for group in comp["instruction_sets"]:
        require(group["repeats"] == 0 and group["reserved"] is None, "instruction set")
        for step in group["instructions"]:
            # The CLI expresses non-zero lifetimes in milliseconds.
            require(step["life"] == 0 or group["tick"] == 1, "tick")
            steps.append(step)
    require(tuple(steps) == case.instructions, "composition instructions")


def check_header(case: Case, info: dict):
    require(info["format"] == "jpx" and not info["departures"], "unexpected JPX structure")
    check_composition(case, info["composition"])
    require(info["layer_count"] == len(info["layers"]) == len(case.layers), "layer count")
    require(len(info["codestreams"]) == len(case.sources()), "codestream count")
    for i, (stream, planes) in enumerate(zip(info["codestreams"], case.sources(), strict=True)):
        header = stream["image_header"]
        require(
            (header["width"], header["height"]) == (PATCH if i else CANVAS)
            and header["components"] == len(planes)
            and stream["component_formats"] == [dict(precision=8, signed=False)] * len(planes),
            "codestream geometry or precision",
        )
    for i, layer in enumerate(info["layers"]):
        streams = case.registration[i] if case.registration else (i,)
        require(layer["index"] == i and tuple(layer["codestreams"]) == streams, "layer selection")
        require(
            [(c["method"], c["space"]) for c in layer["color_specifications"]] == [("enumerated", 16)],
            "expected sRGB",
        )
        registration = None
        if case.registration:
            unit = dict(x=1, y=1)
            registration = dict(
                grid=unit,
                codestreams=[
                    dict(codestream=n, resolution=unit, offset=dict(x=0, y=0)) for n in streams
                ],
            )
        require(layer["registration"] == registration, "registration grid or ordering")
        channels = None
        if case.opacity_kind and i == 1:
            channels = [dict(channel=c, kind=0, association=c + 1) for c in range(3)]
            channels.append(dict(channel=3, kind=case.opacity_kind, association=0))
        require(
            layer["channel_definitions"] == channels and layer["opacity"] is None, "channel definitions"
        )


def pgx(root: Path, prefix: str, size: tuple[int, int], channels: int, count=None):
    """Accept exactly one planar result, or every plane of an expected frame sequence."""
    w, h = size
    names = [prefix] if count is None else [f"{prefix}_{i}" for i in range(count)]
    paths = [[root / f"{name}_{i}.pgx" for i in range(channels)] for name in names]
    require(
        set(root.glob(f"{prefix}*.pgx")) == {path for row in paths for path in row},
        f"{prefix} missing or extra PGX files",
    )

    def read(path):
        header, _, plane = path.read_bytes().partition(b"\n")
        require(
            header in (f"PG ML +8 {w} {h}".encode(), f"PG ML + 8 {w} {h}".encode())
            and len(plane) == w * h,
            f"invalid unsigned 8-bit PGX {path.name}",
        )
        return plane

    return [tuple(map(read, row)) for row in paths]


def digest(data: bytes):
    return sha256(data).hexdigest()


def measurement(expected: Planes, observed: Planes):
    errors = {
        ch: compare(a, b) for ch, a, b in zip("RGBA"[: len(expected)], expected, observed, strict=True)
    }
    return dict(
        expected_sha256=digest(b"".join(expected)),
        observed_sha256=digest(b"".join(observed)),
        channels=errors,
        exact=expected == observed,
    )


def exercise(p: Probe, case: Case) -> Path:
    """Write the case and check every layer and frame before trying another reader."""
    root = p.root / case.name
    root.mkdir()
    inputs = {}
    for i, planes in enumerate(case.sources()):
        w, h = PATCH if i else CANVAS
        magic, ext = ("P6", "ppm") if len(planes) == 3 else ("P5", "pgm")
        data = f"{magic}\n{w} {h}\n255\n".encode() + b"".join(map(bytes, zip(*planes, strict=True)))
        path = f"source{i}.{ext}"
        (root / path).write_bytes(data)
        inputs[path] = digest(data)

    def run(*args):
        result = p.run([p.codec, *args], root)
        require(result.returncode == 0, f"{case.name} {args[0]} failed")
        return result.stdout

    run("encode", "--levels", "1", "--canvas", "32x24", *case.options.split(), *inputs, "image.jpx")
    info = json.loads(run("info", "--jpx", "--json", "image.jpx"))
    check_header(case, info)
    layers = []
    for i, layer in enumerate(case.layers):
        run("decode", "--layer", str(i), "image.jpx", f"layer{i}.pgx")
        [observed] = pgx(root, f"layer{i}", PATCH if i else CANVAS, len(layer))
        layers.append(measurement(layer, observed))
    run("decode", "--frame", "all", "image.jpx", "frame.pgx")
    actual = pgx(root, "frame", CANVAS, 4, len(case.frames))
    frames = [measurement(a, b) for a, b in zip(case.frames, actual, strict=True)]
    p.record(
        case=case.name,
        result="self-check",
        inputs=inputs,
        jpx_sha256=digest((root / "image.jpx").read_bytes()),
        composition=info["composition"],
        codestreams=info["codestreams"],
        layers=info["layers"],
        layer_samples=layers,
        frames=frames,
    )
    require(all(item["exact"] for item in layers + frames), f"{case.name} sample mismatch")
    return root


def classify(case: Case, rgb: Planes):
    """The first codestream covers the canvas but cannot be a composed picture."""
    require(
        all(frame[:3] != layer[:3] for frame in case.frames for layer in case.layers),
        "non-discriminating picture",
    )
    if rgb == BACKGROUND:
        return "fallback RGB only"
    if rgb == case.frames[0][:3]:
        return "first picture RGB match"
    return "different RGB"


def openjpeg(p: Probe, tool: Path, version: str, case: Case, root: Path):
    result = p.run([tool, "-i", "image.jpx", "-o", "peer.pgx"], root)
    fields = dict(
        case=case.name,
        direction="Emuella to OpenJPEG",
        version=version,
        request="default image as RGB PGX",
    )
    if result.returncode:
        p.record(**fields, result="inconclusive", exit_code=result.returncode)
        return
    [rgb] = pgx(root, "peer", CANVAS, 3)
    p.record(
        **fields,
        result=classify(case, rgb),
        fallback=measurement(BACKGROUND, rgb),
        first_picture=measurement(case.frames[0][:3], rgb),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--openjpeg", type=Path, help="absolute path to opj_decompress")
    args = parser.parse_args()
    tools = {"opj_decompress": args.openjpeg} if args.openjpeg else {}
    with Probe(args.output, tools) as p:
        if args.openjpeg:
            help_text = p.run([args.openjpeg, "-h"], p.root)
            version = re.search(
                rb"openjp2 library v([0-9.]+[0-9])", help_text.stdout + help_text.stderr
            )
            if help_text.returncode not in (0, 1) or not version:
                raise ProbeError("unidentified OpenJPEG build")
        for case in cases():
            root = exercise(p, case)
            if args.openjpeg:
                openjpeg(p, args.openjpeg, version[1].decode(), case, root)


if __name__ == "__main__":
    main()
