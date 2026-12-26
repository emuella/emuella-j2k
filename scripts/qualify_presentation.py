"""Optional, synthetic JP2/JPH presentation and native-component comparisons."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import struct
from struct import pack
import zlib

from interop_probe import Probe, ProbeError, compare


W, H = 7, 3
COMPRESS = Path("/usr/bin/opj_compress")
DECOMPRESS = Path("/usr/bin/opj_decompress")
TRANSICC = Path("/usr/bin/transicc")
RGB = (8, 8, 8)
ENCODE = ("encode", "--levels", "0", "--component-transform", "off")
FIELDS = {
    b"RGB ": ("RGB_R RGB_G RGB_B", 255),
    b"3CLR": ("3CLR_1 3CLR_2 3CLR_3", 100),
    b"YCbr": ("CHAN_1 CHAN_2 CHAN_3", 1),
}


def require(condition, detail):
    if not condition:
        raise ProbeError(detail)


def run(p, root, *argv, status=0):
    result = p.run(list(argv), root)
    require(result.returncode == status, f"{root.name}: {argv} exited {result.returncode}")
    return result.stderr if status == 2 or argv[0] == TRANSICC else result.stdout


def versions(p):
    versions = {}
    for tool in (COMPRESS, DECOMPRESS, TRANSICC):
        if tool == TRANSICC:
            match = re.search(rb"LittleCMS ([\d.]+)", run(p, p.root, tool))
        else:
            match = re.search(rb"openjp2 library v(\d+\.\d+\.\d+)", run(p, p.root, tool, "-h", status=1))
        require(match, f"cannot identify {tool}")
        versions[tool.name] = match[1].decode()
    return versions


def values(n, depth):
    # Negative depths denote signed components. Include both extremes.
    size = 1 << abs(depth)
    samples = [(17 + 35*n + 37*i + 17*n*i + 61417*i*i) % size for i in range(W * H)]
    samples[n:n+2] = [0, size - 1]
    return [v - (size // 2 if depth < 0 else 0) for v in samples]


def storage(depth):
    return 1 if abs(depth) <= 8 else 2 if abs(depth) <= 16 else 4


def binary(depth, samples):
    size = storage(depth)
    return b"".join(v.to_bytes(size, "big", signed=depth < 0) for v in samples)


def write_planes(root, depths, planes):
    names = []
    for i, (depth, plane) in enumerate(zip(depths, planes, strict=True)):
        name = f"in{i}.pgx"
        header = f"PG ML {'-' if depth < 0 else '+'} {abs(depth)} {W} {H}\n"
        (root / name).write_bytes(header.encode() + binary(depth, plane))
        names.append(name)
    return names


def read_planes(root, stem, depths):
    paths = [root / f"{stem}_{i}.pgx" for i in range(len(depths))]
    require(set(root.glob(f"{stem}*.pgx")) == set(paths), f"{stem}: wrong PGX set")
    planes = []
    for path, depth in zip(paths, depths, strict=True):
        header, _, data = path.read_bytes().partition(b"\n")
        sign = "-" if depth < 0 else "+"
        forms = [f"PG ML {sign}{gap}{abs(depth)} {W} {H}".encode() for gap in (" ", "")]
        require(header in forms, f"{path}: PGX format")
        size = storage(depth)
        require(len(data) == W * H * size, f"{path}: wrong PGX extent")
        planes.append([int.from_bytes(data[i:i+size], "big", signed=depth < 0)
                       for i in range(0, len(data), size)])
    return planes


def inspect(p, root, file, depths, colour=None, rendered=True):
    info = json.loads(run(p, root, p.codec, "info", "--json", file))
    kind = "htj2k" if file.suffix == ".jph" else "j2k"
    require(info["format"] == file.suffix[1:] and info["codestream"]["kind"] == kind
            and info["codestream"]["component_transform"] is False, "wrong coding")
    if colour:
        container = info["container"]
        require(container["brand"] == info["format"] + " " and container["color"] == colour
                and info["decodes"]["rendered"] is rendered, "wrong presentation")
    for i, (actual, depth) in enumerate(zip(info["components"], depths, strict=True)):
        fields = dict(index=i, width=W, height=H, signed=depth < 0, precision=abs(depth),
                      horizontal_separation=1, vertical_separation=1, x_origin=0, y_origin=0,
                      transform="reversible_5_3", decomposition_levels=0)
        require(fields.items() <= actual.items(), f"{file}: wrong component {i}")
    return dict(file_sha256=hashlib.sha256(file.read_bytes()).hexdigest(),
                format=info["format"], kind=kind, depths=depths, grid=[W, H], colour=colour)


def decode(p, root, file, depths, *, peer=False, native=False):
    stem = file.stem + ("-peer" if peer else "-native" if native else "-rendered")
    if peer:
        run(p, root, DECOMPRESS, "-i", file, "-o", stem + ".pgx")
    else:
        options = ["--components", "all"] if native else []
        run(p, root, p.codec, "decode", *options, file, stem + ".pgx")
    return read_planes(root, stem, depths)


def box(data, kind):
    """Select one box in the probes' short, explicit-length box lists."""
    matches = []
    while data:
        length, name = struct.unpack_from(">I4s", data)
        require(8 <= length <= len(data), "bad box extent")
        if name == kind:
            matches.append(data[8:length])
        data = data[length:]
    require(len(matches) == 1, f"expected one {kind!r}")
    return matches[0]


def rgba_png(planes):
    def chunk(kind, body):
        return pack(">I", len(body)) + kind + body + pack(">I", zlib.crc32(kind + body))

    ihdr = pack(">IIBBBBB", W, H, 16, 6, 0, 0, 0)
    pixels = b"".join(pack(">4H", *pixel) for pixel in zip(*planes, strict=True))
    rows = b"".join(b"\0" + pixels[i:i+8*W] for i in range(0, len(pixels), 8*W))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def exchange(p, name, depths, reverse=False):
    root = p.root / name
    root.mkdir()
    file = root / name
    alpha = file.suffix != ".j2k"
    planes = [values(i, depth) for i, depth in enumerate(depths)]
    if reverse:
        if alpha:
            planes.reverse()  # RGBA, with a coloured pixel at opacity zero.
            source, options = "in.png", []
            data = rgba_png(planes)
        else:
            source, options = "in.raw", ["-F", f"{W},{H},5,16,s"]
            data = b"".join(binary(-16, band) for band in planes)
        (root / source).write_bytes(data)
        run(p, root, COMPRESS, "-n", "1", "-mct", "0", *options, "-i", source, "-o", file)
    else:
        options = ["--color", "srgb", "--channels", "0=opacity,1=color:3,2=color:2,3=color:1"]
        inputs = write_planes(root, depths, planes)
        data = b"".join((root / path).read_bytes() for path in inputs)
        run(p, root, p.codec, *ENCODE, *(options if alpha else []), *inputs, file)

    fields = inspect(p, root, file, depths, "srgb" if alpha else None)
    native = decode(p, root, file, depths, native=True)
    require(native == planes, f"{name}: native samples changed")
    target = planes
    if alpha:
        # Inspect both the association and the samples. PGX alone carries no alpha type.
        cdef = box(box(file.read_bytes(), b"jp2h"), b"cdef")
        mapping = [(0, 1), (0, 2), (0, 3), (1, 0)]
        if not reverse:
            mapping.reverse()
            target = planes[::-1]
        expected = pack(">H", 4) + b"".join(pack(">3H", i, *m) for i, m in enumerate(mapping))
        require(cdef == expected, "wrong channel definitions")
        fields["cdef"] = mapping
        require(decode(p, root, file, depths) == target, "wrong RGBA samples")
    if not reverse:
        require(decode(p, root, file, depths, peer=True) == target, f"{name}: peer mismatch")
    p.record(case=name, direction="OpenJPEG to Emuella" if reverse else "Emuella to OpenJPEG",
             operation="straight RGBA" if alpha else "native", result="exact",
             samples=len(depths)*W*H, input_sha256=hashlib.sha256(data).hexdigest(), **fields)


def profile(version, device, space):
    """Synthetic matrix profile like the file_writing fixtures, with distinct TRCs."""
    def xyz(column):
        return pack(">4s4x3i", b"XYZ ", *(round(v * 65536) for v in column))

    def text(value):
        body = value.encode("utf-16be")
        return pack(">4s4x2I4s2I", b"mluc", 1, 12, b"enAU", len(body), 28) + body

    white = xyz((0.9642, 1.0, 0.8249))
    tags = {b"desc": text("Probe"), b"cprt": text("Emuella"), b"wtpt": white}
    if version == 2:
        tags[b"desc"] = pack(">4s4xI6s78x", b"desc", 6, b"Probe\0")
        tags[b"cprt"] = b"text" + bytes(4) + b"Emuella\0"
    for band, power, column in (
        (b"r", 512, (0.4361, 0.2225, 0.0139)),
        (b"g", 384, (0.3851, 0.7169, 0.0971)),
        (b"b", 256, (0.1431, 0.0606, 0.7141)),
    ):
        tags[band + b"XYZ"] = xyz(column)
        tags[band + b"TRC"] = pack(">4s4xIH", b"curv", 1, power)

    out = bytearray(132 + 12 * len(tags))
    out[8:24] = bytes([version, 0x30, 0, 0]) + device + space + b"XYZ "
    out[24:40] = pack(">6H4s", 2020, 1, 1, 0, 0, 0, b"acsp")
    out[68:80] = white[8:]
    struct.pack_into(">I", out, 128, len(tags))
    for i, (name, body) in enumerate(tags.items()):
        struct.pack_into(">4sII", out, 132 + i * 12, name, len(out), len(body))
        out.extend(body)
        out.extend(bytes(-len(out) % 4))
    struct.pack_into(">I", out, 0, len(out))
    return bytes(out)


def cgats(space, planes):
    fields, scale = FIELDS[space]
    lines = ["CGATS.17", "NUMBER_OF_FIELDS 4", "BEGIN_DATA_FORMAT", f"SAMPLE_ID {fields}",
             "END_DATA_FORMAT", f"NUMBER_OF_SETS {W * H}", "BEGIN_DATA"]
    for i, pixel in enumerate(zip(*planes, strict=True)):
        lines.append(str(i) + " " + " ".join(str(x * scale / 255) for x in pixel))
    return "\n".join([*lines, "END_DATA", ""])


def read_colours(text):
    """Match every output by sample ID and clip to sRGB8 before half-up rounding."""
    rows = [line.split() for line in text.splitlines() if line.strip()]
    start = len(rows) - W * H - 2
    schema = [["BEGIN_DATA_FORMAT"], ["SAMPLE_ID", "RGB_R", "RGB_G", "RGB_B"],
              ["END_DATA_FORMAT"]]
    require(start >= 5 and rows[start] == ["BEGIN_DATA"] and rows[-1] == ["END_DATA"],
            "wrong CGATS table size")
    header = [row for row in rows[:start] if row[0] not in ("CGATS.17", "ORIGINATOR", "#")]
    require([row for row in header if row[0].startswith("NUMBER_")] in (
                [["NUMBER_OF_SETS", str(W * H)], ["NUMBER_OF_FIELDS", "4"]],
                [["NUMBER_OF_FIELDS", "4"], ["NUMBER_OF_SETS", str(W * H)]])
            and [row for row in header if not row[0].startswith("NUMBER_")] == schema,
            "wrong CGATS fields")
    planes = [[], [], []]
    for i, row in enumerate(rows[start+1:-1]):
        require(len(row) == 4 and row[0] == str(i), "misaligned CGATS sample")
        for plane, value in zip(planes, row[1:], strict=True):
            sample = float(value)
            require(math.isfinite(sample), "non-finite colour")
            plane.append(math.floor(min(255, max(0, sample)) + 0.5))
    return planes


def differences(left, right):
    return {band: compare(a, b) for band, a, b in zip("RGB", left, right, strict=True)}


def refuse_display(p, root, file, inputs, planes, icc):
    negative = profile(2, b"mntr", b"YCbr")
    (root / "bad.icc").write_bytes(negative)
    refusal = run(p, root, p.codec, *ENCODE, "--icc-profile", "bad.icc", *inputs,
                  "bad.jp2", status=2)
    require(b"for RGB data only" in refusal and not (root / "bad.jp2").exists(), "writer control")
    data = file.read_bytes()
    require(data.count(icc) == 1, "cannot isolate profile")
    bad = root / "bad.jp2"
    bad.write_bytes(data.replace(icc, negative))
    fields = inspect(p, root, bad, RGB, "restricted_icc_profile", rendered=False)
    refusal = run(p, root, p.codec, "decode", bad, "bad.pgx", status=2)
    require(b"unsupported ColorModel" in refusal and not list(root.glob("bad*.pgx")), "reader control")
    require(decode(p, root, bad, RGB, native=True) == planes, "lost components on refusal")
    p.record(case="v2-mntr-YCbr", result="self-check", operation="refused write and render",
             **fields)


def colour_result(planes, rendered, constant):
    if rendered == planes:
        return "unchanged device samples"
    if constant and any(len(set(band)) > 1 for band in rendered):
        return "non-uniform output for constant input"
    return "measurement"


def matrix(p, version, device, space, suffix, constant=False):
    name = f"v{version}-{device.decode()}-{space.decode().strip()}" + ("-flat" if constant else "")
    root = p.root / name
    root.mkdir()
    file = root / f"matrix.{suffix}"
    icc = profile(version, device, space)
    (root / "in.icc").write_bytes(icc)
    planes = [values(i, 8) for i in (3, 2, 1)]
    for i, plane in enumerate(planes):
        plane[:6] = [0, 255, *[255 * (i == n) for n in range(3)], 128]
        if constant:
            plane[:] = [128] * (W * H)
    inputs = write_planes(root, RGB, planes)
    run(p, root, p.codec, *ENCODE, "--icc-profile", "in.icc", *inputs, file)
    fields = inspect(p, root, file, RGB, "restricted_icc_profile")
    require(box(box(file.read_bytes(), b"jp2h"), b"colr") == b"\2\0\0" + icc, "wrong ICC method")
    run(p, root, p.codec, "decode", "--icc-profile", "0", file, "out.icc")
    require((root / "out.icc").read_bytes() == icc, "wrong extracted profile")
    require(decode(p, root, file, RGB, native=True) == planes, "changed device samples")
    actual = decode(p, root, file, RGB)
    peer = decode(p, root, file, RGB, peer=True)
    table = cgats(space, planes).encode()
    (root / "in.txt").write_bytes(table)
    run(p, root, TRANSICC, "-iout.icc", "-o*sRGB", "-t1", "-c0", "in.txt", "out.txt")
    reference = read_colours((root / "out.txt").read_text(encoding="ascii"))
    for rendered in (actual, reference):
        require(colour_result(planes, rendered, constant) == "measurement", "failed ICC control")
        if not constant:
            require([band[:5] for band in rendered] == [band[:5] for band in planes],
                    "wrong black, white, primaries or CGATS units")
    fields.update(case=name, operation="restricted ICC to sRGB8",
                  profile_sha256=hashlib.sha256(icc).hexdigest(),
                  cgats_sha256=hashlib.sha256(table).hexdigest())
    p.record(direction="extracted profile to Little CMS", result="measurement",
             errors=differences(actual, reference), **fields)
    p.record(direction="Emuella to OpenJPEG", result=colour_result(planes, peer, constant),
             errors=differences(actual, peer), **fields)
    if version == 2 and not constant:
        refuse_display(p, root, file, inputs, planes, icc)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    tools = {tool.name: tool for tool in (COMPRESS, DECOMPRESS, TRANSICC)}
    with Probe(args.output, tools) as p:
        p.record(versions=versions(p))
        exchange(p, "native.j2k", (20, -18, 16, 12))
        exchange(p, "signed.j2k", (-16,) * 5, reverse=True)
        exchange(p, "abgr.jp2", (8,) * 4)
        exchange(p, "abgr.jph", (8,) * 4)
        exchange(p, "rgba.jp2", (16,) * 4, reverse=True)
        matrix(p, 4, b"mntr", b"RGB ", "jph")
        matrix(p, 2, b"scnr", b"YCbr", "jp2")
        matrix(p, 2, b"scnr", b"YCbr", "jp2", constant=True)
        matrix(p, 4, b"scnr", b"3CLR", "jph")
        matrix(p, 4, b"mntr", b"3CLR", "jp2")


if __name__ == "__main__":
    main()
