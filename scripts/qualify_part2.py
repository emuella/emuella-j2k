"""Optional, synthetic Part 2 exchanges. Run from a clean checkout, see the guide."""

import argparse
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path
import re
import struct
import subprocess

from interop_probe import Probe, ProbeError, compare

W, H = 19, 13
V = tuple((37*x + 71*y + 13*x*y) % 256 for y in range(H) for x in range(W))
RGB = (V, tuple(255-x for x in V), tuple(x ^ 87 for x in V))
STAGES = """stage collection inputs 0 1 2 outputs 0 1 2 array signed-16 0 1 0 1 0 0 0 0 1
stage collection inputs 0 1 2 outputs 0 1 2 array signed-16 1 0 0 0 0 1 0 1 0
offsets signed-16 128 128 128
"""
SIZ, CAP, COD, COC, QCD, QCC = 0x51, 0x50, 0x52, 0x53, 0x5C, 0x5D
DCO, VMS, DFS, ADS, MCT, MCC, NLT, MCO, CBD, ATK = range(0x70, 0x7A)
SOT, SOD = 0x90, 0x93


class ObservationError(ProbeError):
    """The result cannot substantiate the requested comparison."""


def require(condition, reason):
    if not condition:
        raise ObservationError(reason)


def signed(bits):
    # Include both extrema, their neighbours and both sides of zero.
    m = 1 << (bits - 1)
    values = (-m, 1-m, -m//2, -2, -1, 0, 1, 2, m-2, m-1)
    return tuple(values[i % len(values)] if i % 13 < 10 else (v-128)*(m//128)
                 for i, v in enumerate(V))


def mapped(values, bits):
    return tuple(x if x >= 0 else -(1 << (bits-1)) - 1 - x for x in values)


@dataclass(frozen=True)
class Case:
    feature: str
    ht: bool
    options: str = "--levels 1"
    settings: str = ""
    planes: tuple = (V,)
    bits: int = 8
    signed: bool = False
    measure: bool = False
    # Authored main header additions and image planes for decoder-only features.
    extra: tuple = ()
    expected: tuple = ()

    @property
    def name(self):
        return ("ht-" if self.ht else "classic-") + self.feature


def decoder_cases(ht):
    # The input of each stage comes from ordinary, level-shifted packet data.
    a, b, c = planes = tuple(tuple(96 + ((v + i*k) % 64) for i, v in enumerate(p))
                             for k, p in enumerate(RGB))

    def stage(kind, offsets, descriptor, prediction=()):
        collection = bytes([kind]) + bytes([0, 3, 0, 1, 2])*2 + descriptor
        return (
            (CBD, b"\x80\x03\x07"), *prediction,
            (MCT, struct.pack(">6H", 0, 0x201, 0, *offsets)),
            (MCC, struct.pack(">HBHH", 0, 1, 0, 1) + collection),
            (MCO, b"\x01\x01"),
        )

    # Two successive predictions. The last uses the reconstructed second plane.
    dependency = stage(0, (128, 0, 256), b"\1\1\1",
                       ((MCT, struct.pack(">8h", 0, 1, 0, 1, 1, 0, -1, 1)),))
    second = tuple(x+y-128 for x, y in zip(a, b))
    third = tuple(z+128-y for z, y in zip(c, second))
    yield Case("dependency", ht, "--levels 0", planes=planes, extra=dependency,
               expected=(a, second, third))

    # Two low coefficients and one high, one 5-3 level starting at zero.
    wavelet = stage(3, (128,)*3, b"\1\1\1" + bytes(4))
    left, right = [tuple(x-(z-127)//2 for x, z in zip(p, c)) for p in (a, b)]
    middle = tuple((x+y)//2+z-128 for x, y, z in zip(left, right, c))
    yield Case("wavelet", ht, "--levels 0", planes=planes, extra=wavelet,
               expected=(left, middle, right))

    # Integer coefficients, unit steps, no spatial synthesis. Midpoint, ties even.
    levels = tuple(128 + 2*(v % 9 - 4) for v in V)
    args = "--levels 0 --steps 8:0 --guard-bits 3"
    # Retain no neighbour bits. Alpha 1/2 squares the non-zero midpoint magnitude.
    masked = tuple(128 + (x-128)*(abs(x-128)+1) for x in levels)
    yield Case("mask", ht, args, planes=(levels,), measure=True,
               extra=((VMS, bytes([255, 255, 0, 1, 0, 64, 128])),), expected=(masked,))

    def value(i, x):
        if i//W >= 8 or i % W >= 16 or x == 128:
            return x
        # QPD at precincts 0 and 1, QPC overrides the second one.
        step = 1.5 if i % W < 8 else 1.25
        return 128 + (1 if x > 128 else -1)*round((abs(x-128)+0.5)*step)

    qpd = tuple((0x5A, bytes([0, i, 0x62, 0x44, 0])) for i in (0, 1))
    qpc = (0x5B, bytes([0, 0, 1, 0x62, 0x42, 0]))
    yield Case("precinct", ht, args + " --precincts 8x8", planes=(levels,), measure=True,
               extra=(*qpd, qpc), expected=(tuple(value(i, x) for i, x in enumerate(levels)),))


def cases():
    for ht in (False, True):
        for bits in (8, 16):
            yield Case(f"sign-{bits}", ht, "--levels 1 --point-transform sign-magnitude",
                       planes=(signed(bits),), bits=bits, signed=True)
        yield Case("gamma", ht, "--levels 1 --point-transform gamma:131070,65535,0,65535,0:8",
                   measure=True)
        yield Case("table", ht, settings="point-transform table precision 8 coded-bits 8 values 0 35 255",
                   measure=True)
        yield Case("offset", ht, "--levels 1 --dc-offsets unsigned-8:112")
        yield Case("stages", ht, "--levels 0 --steps 12:0", STAGES, RGB, measure=True)
        yield Case("deadzone", ht, "--levels 0 --steps 5:0 --deadzone 16384", measure=True)
        yield Case("trellis", ht, "--levels 0 --steps 5:0 --trellis on", measure=True)
        yield Case("dfs", ht, settings="component 1 splits horizontal", planes=RGB)
        yield Case("dfs-wide", ht, settings="component 1 splits horizontal", planes=RGB)
        yield Case("ads", ht, settings="splits both depths 2")
        yield Case("ads-explicit", ht, settings="splits both depths 2 structure both both both")
        yield Case("kernel", ht, settings="kernel reversible step 1 0 -1 step 3 0 1")
        yield Case("kernel-real", ht, "--levels 1 --steps 10:0,11:0,11:0,12:0",
                   "kernel irreversible scale 1 step -0.5 step 0.125", measure=True)
        if ht:
            yield Case("kernel-16", ht, settings="kernel reversible step 9 0 -256 step 8 0 32")
            yield Case("sign-8-lossy", ht,
                       "--levels 1 --point-transform sign-magnitude --steps 8:0,9:0,9:0,10:0",
                       planes=(signed(8),), signed=True, measure=True)
            yield Case("bypass", ht, "--levels 0 --bypass-start 2 --component 1 --coder classic --style bypass",
                       planes=RGB)
        else:
            yield Case("bypass", ht, "--levels 0 --style bypass --bypass-start 2")
        yield from decoder_cases(ht)


def pgx(case, values):
    header = f"PG ML {'-' if case.signed else '+'}{case.bits} {W} {H}\n"
    return header.encode() + b"".join(x.to_bytes(case.bits//8, "big", signed=case.signed)
                                      for x in values)


def headers(data):
    """Walk the one tile as far as SOD, never search entropy for a marker."""
    require(data.startswith(b"\xffO") and data.endswith(b"\xff\xd9"), "missing SOC/EOC")
    pos = 2
    result = []
    while pos + 4 <= len(data):
        prefix, tag, length = struct.unpack_from(">BBH", data, pos)
        require(prefix == 255, "invalid marker prefix")
        if tag == SOD:
            return result, data[pos:]
        end = pos + 2 + length
        require(length >= 2 and end <= len(data), "bad marker length")
        result.append((tag, data[pos+4:end]))
        pos = end
    raise ObservationError("missing SOD")


def assemble(parts, tail):
    return b"\xffO" + b"".join(struct.pack(">BBH", 255, tag, len(body)+2) + body
                              for tag, body in parts) + tail


def replace(parts, tag, value):
    require(sum(t == tag for t, _ in parts) == 1, f"expected one marker {tag:02x}")
    return [(t, value if t == tag else body) for t, body in parts]


def authored(case, data):
    parts, tail = headers(data)
    fields = dict(parts)
    if case.feature == "dfs-wide":
        require(fields.get(DFS) == b"\x01\x01\x80", "expected compact horizontal DFS index 1")
        return assemble(replace(parts, DFS, b"\0" + fields[DFS]), tail)
    flag, transform = {"dependency": (0x100, 2), "wavelet": (0x100, 4),
                       "mask": (8, 0), "precinct": (0x800, 0)}[case.feature]
    siz, cod = fields[SIZ], fields[COD]
    parts = replace(parts, SIZ, struct.pack(">H", 0x8000 | flag | int.from_bytes(siz[:2])) + siz[2:])
    parts = replace(parts, COD, cod[:4] + bytes([transform]) + cod[5:])
    if case.feature == "precinct":
        tile, size, index, count = struct.unpack(">HIBB", fields[SOT])
        parts = replace(parts, SOT, struct.pack(">HIHH", tile, size+2, index, count))
    require(parts[-1][0] == SOT, "unexpected tile overrides")
    return assemble([*parts[:-1], *case.extra, parts[-1]], tail)


def generate(p, case, folder):
    args = [p.codec, "encode", "--coder", "high-throughput" if case.ht else "classic",
            "--component-transform", "off", *case.options.split()]
    if case.settings:
        (folder / "part2.txt").write_text(case.settings, encoding="ascii")
        args.extend(["--part2", "part2.txt"])
    for i, plane in enumerate(case.planes):
        name = f"source_{i}.pgx"
        (folder / name).write_bytes(pgx(case, plane))
        args.append(name)
    for i, plane in enumerate(case.expected or case.planes):
        (folder / f"expected_{i}.pgx").write_bytes(pgx(case, plane))
    out = "base.j2c" if case.extra or case.feature == "dfs-wide" else "input.j2c"
    require(p.run([*args, out], folder).returncode == 0, f"{case.name} encode failed")
    if case.ht and case.feature == "bypass":
        start = args.index("--bypass-start")
        plain = [*args[:start], *args[start+2:], "baseline.j2c"]
        require(p.run(plain, folder).returncode == 0, "mixed bypass baseline failed")
    data = (folder / out).read_bytes()
    if out == "base.j2c":
        data = authored(case, data)
        (folder / "input.j2c").write_bytes(data)
    return data


def signals(case, data):
    parts, _ = headers(data)
    for marker in (SIZ, COD, QCD, SOT, NLT, DFS, ADS, ATK, CBD, MCO, CAP, COC, DCO, VMS):
        count = sum(t == marker for t, _ in parts)
        require(count == 1 if marker in (SIZ, COD, QCD, SOT) else count <= 1,
                f"{case.name} unexpected count for marker {marker:02x}")
    fields = dict(parts)
    siz, cod, qcd = fields[SIZ], fields[COD], fields[QCD]
    f = case.feature
    flags = {"offset": 1, "deadzone": 2, "trellis": 4, "mask": 8,
             "dfs": 32, "dfs-wide": 32, "ads": 32, "ads-explicit": 32, "kernel": 128,
             "kernel-real": 128, "kernel-16": 128, "stages": 256, "dependency": 256,
             "wavelet": 256, "precinct": 2048, "bypass": 0}
    cap = case.ht or f == "bypass"
    flag = 512 if case.signed or f in ("table", "gamma") else flags[f]
    rsiz = 0x8000 | (0x4000 if cap else 0) | flag
    components = len(case.planes)
    depth = case.bits - 1 + (128 if case.signed or f == "stages" else 0)
    geometry = struct.pack(">H8IH", rsiz, W, H, 0, 0, W, H, 0, 0, components)
    require(siz == geometry + bytes([depth, 1, 1])*components, f"{case.name} SIZ")
    require(len(cod) >= 10 and bool(cod[8] & 64) == case.ht, f"{case.name} coder")
    if case.signed:
        require(cod[4:6] == b"\0\1" and cod[9] == int(not case.measure),
                "NLT requires the selected one-level transform")
    if cap:
        require(CAP in fields and len(fields[CAP]) >= 6, "missing capabilities")
    if case.ht:
        require(int.from_bytes(fields[CAP][:4]) & 0x20000, "HT not declared")
    if case.extra:
        valid = all(item in parts for item in case.extra)
        valid &= cod[4] == {"wavelet": 4, "dependency": 2}.get(f, 0)
        if f == "precinct":
            valid &= len(fields[SOT]) == 10 and cod[10:] == b"\x33"
    elif case.signed:
        valid = fields.get(NLT) == bytes([255, 255, depth, 3])
    elif f == "table":
        valid = fields.get(NLT) == struct.pack(">HBBHIIB3B", 65535, 7, 2, 2,
                                               0, 0xFFFFFFFF, 8, 0, 35, 255)
    elif f == "gamma":
        params = b"".join(n.to_bytes(3) for n in (131070, 65535, 0, 65535, 0))
        valid = fields.get(NLT) == bytes([255, 255, 7, 1]) + params
    elif f == "stages":
        first = struct.pack(">12h", 0, 0x101, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1)
        second = struct.pack(">12h", 0, 0x102, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0)
        offsets = struct.pack(">6h", 0, 0x201, 0, 128, 128, 128)
        valid = (cod[4] == 2 and fields.get(CBD) == b"\x80\3\7"
                 and fields.get(MCO) == b"\2\1\2"
                 and [v[2] for t, v in parts if t == MCC] == [1, 2]
                 and [v for t, v in parts if t == MCT] == [first, second, offsets])
    elif f == "offset":
        valid = fields.get(DCO) == bytes([0, 112])
    elif f == "deadzone":
        valid = qcd[0] & 31 == 4 and qcd[1:] == b"\x40\0\x28\0"
    elif f == "trellis":
        valid = qcd[0] & 31 == 10 and qcd[1:] == b"\x28\0"
    elif f.startswith("dfs"):
        index = b"\1" if f == "dfs" else b"\0\1"
        valid = (fields.get(DFS) == index + b"\1\x80" and fields[COC][:3] == b"\1\0\x81"
                 and parts.index((COC, fields[COC])) < parts.index((SOT, fields[SOT])))
    elif f.startswith("ads"):
        splits = b"\0" if f == "ads" else b"\3\x54"
        valid = (fields.get(ADS) == b"\1\1\x80" + splits and fields[COC][:3] == b"\0\0\x81"
                 and parts.index((COC, fields[COC])) > parts.index((SOT, fields[SOT])))
    elif f.startswith("kernel"):
        real = struct.pack(">HfBBfBf", 0x4A02, 1, 2, 1, -0.5, 1, 0.125)
        integer = bytes([0x58, 2, 2, 1, 0, 1, 255, 3, 0, 1, 1])
        if f == "kernel-16":
            integer = struct.pack(">HBBhBhBhBh", 0x5902, 2, 9, 0, 1, -256, 8, 0, 1, 32)
        valid = cod[9] == 2 and fields.get(ATK) == (real if case.measure else integer)
    else:
        classic = fields[COC][5] if case.ht else cod[8]
        valid = (f == "bypass" and classic == 1 and cod[0] == 32 and cod[10:] == b"\0\1"
                 and int.from_bytes(fields[CAP][:4]) & 0x40000000
                 and fields[CAP][4:6] == b"\x80\0")
    require(valid, f"{case.name} selection missing or different")
    # Retain selected fields without peer comments, packets or image data.
    return dict(rsiz=rsiz, width=W, height=H, components=components, bits=case.bits,
                signed=case.signed, coding_style=list(cod), quantisation=list(qcd),
                markers=[tag for tag, _ in parts],
                component_coding=list(fields.get(COC, b"")),
                nlt_type=fields[NLT][3] if NLT in fields else None,
                dfs_index_bits=8*(len(fields[DFS])-2) if DFS in fields else None,
                stage_order=list(fields[MCO][1:]) if MCO in fields else None)


def control(case, data, folder):
    """Change one operation on unchanged packets. Some controls cannot decode."""
    if case.extra:
        return (folder / "base.j2c").read_bytes()
    parts, tail = headers(data)
    h = dict(parts)
    f = case.feature
    if NLT in h or f in ("deadzone", "trellis"):
        # Removing the only Part 2 operation also withdraws its declaration.
        # Preserve HT signalling, the guard bits and the expounded step.
        parts = replace(parts, SIZ, bytes([64 if case.ht else 0, 0]) + h[SIZ][2:])
        if NLT in h:
            parts = [(t, v) for t, v in parts if t != NLT]
        else:
            parts = replace(parts, QCD, bytes([(h[QCD][0] & 224) | 2]) + h[QCD][-2:])
    elif f == "offset":
        parts = replace(parts, DCO, bytes([0, 128]))
    elif f == "stages":
        parts = replace(parts, MCO, b"\2\2\1")
    elif f.startswith("dfs"):
        parts = replace(parts, DFS, h[DFS][:-1] + b"\xc0")  # vertical
    elif f.startswith("ads"):
        parts = replace(parts, ADS, b"\1\1\x40\0")  # no further split
    elif f.startswith("kernel"):
        # Substitute the default spatial kernel.
        parts = replace(parts, COD, h[COD][:9] + bytes([0 if case.measure else 1]))
    elif f == "bypass":
        parts = replace(parts, COD, h[COD][:-1] + b"\3")
    return assemble(parts, tail)


def read_pgx(path, case):
    header, _, payload = path.read_bytes().partition(b"\n")
    sign = b"-" if case.signed else b"[+]"
    fields = re.fullmatch(rb"PG ML " + sign + rb" ?(\d+) (\d+) (\d+)", header)
    require(fields and tuple(map(int, fields.groups())) == (case.bits, W, H),
            "different PGX layout, sign, depth or extent")
    require(len(payload) == W*H*case.bits//8, "incomplete or extra PGX samples")
    fmt = {8: "b", 16: "h"}[case.bits]
    return tuple(x for x, in struct.iter_unpack(">" + (fmt if case.signed else fmt.upper()), payload))


def pgx_set(folder, stem, case, opj=False):
    many = opj or len(case.planes) > 1
    files = [folder / (f"{stem}_{i}.pgx" if many else f"{stem}.pgx")
             for i in range(len(case.planes))]
    require(set(folder.glob(stem + "*.pgx")) == set(files), "unexpected PGX component set")
    return tuple(read_pgx(path, case) for path in files)


def flip(values):
    return tuple(v for row in reversed(range(H)) for v in values[row*W:(row+1)*W])


def pfm(case):
    # Count the top bits as integers, preserving even the sign of a floating zero.
    return f"Pf\n{W} {H}\n-1.0\n".encode() + b"".join(
        struct.pack("<i", x << (32-case.bits)) for x in flip(case.planes[0]))


def read_pfm(data, case):
    header = re.match(f"Pf\n{W} {H}\n".encode() + rb"-1(?:\.0+)?\n", data)
    require(header and len(data) == header.end() + W*H*4, "unexpected PFM layout or extent")
    words = [x for x, in struct.iter_unpack("<i", data[header.end():])]
    shift = 32-case.bits
    require(all(x % (1 << shift) == 0 for x in words), "PFM padding changed")
    return (flip([x >> shift for x in words]),)


def read_pnm(data, case):
    n = len(case.planes)
    header = f"{'P6' if n == 3 else 'P5'}\n{W} {H}\n255\n".encode()
    require(not case.signed and case.bits == 8 and data.startswith(header)
            and len(data) == len(header) + W*H*n, "unexpected PNM domain or extent")
    return tuple(tuple(data[len(header)+c::n]) for c in range(n))


def metrics(expected, actual):
    require(len(actual) == len(expected), "different plane count")
    return [compare(a, b) for a, b in zip(expected, actual, strict=True)]


def ours(p, folder, case, source, stem):
    proc = p.run([p.codec, "decode", "--components", "all", source, stem + ".pgx"], folder)
    require(proc.returncode >= 0, "Emuella terminated abnormally")
    if proc.returncode:
        return None
    return pgx_set(folder, stem, case)


def check_case(p, folder, case, data, *, inbound=False):
    observed = signals(case, data)
    expected = case.expected or case.planes
    actual = ours(p, folder, case, "input.j2c", "ours")
    require(actual is not None, f"{case.name} Emuella decode failed")
    if not inbound and (not case.measure or case.expected):
        require(actual == expected, f"{case.name} disagrees with authored answer")
    alternative = control(case, data, folder)
    require(alternative != data, f"{case.name} needs a distinguishing control")
    (folder / "control.j2c").write_bytes(alternative)
    other = ours(p, folder, case, "control.j2c", "alternate")
    if case.feature in ("deadzone", "trellis"):
        require(other is not None, f"{case.name} plain quantisation control failed")
    require(other != actual, f"{case.name} insensitive to the control")
    if case.signed and not case.measure:
        require(other == (mapped(expected[0], case.bits),), "signed NLT control mismatch")
    if case.extra:
        require(other == case.planes, "base planes do not match decoder-only input")
    details = dict(case=case.name, sha256=sha256(data).hexdigest(), signals=observed,
                   control="refused" if other is None else metrics(actual, other),
                   control_sha256=sha256(alternative).hexdigest())
    if case.ht and case.feature == "bypass":
        baseline = (folder / "baseline.j2c").read_bytes()
        parts, packets = headers(baseline)
        h = dict(parts)
        require(h[COD][8:] == b"\x40\1" and h[COC][5] == 1 and h[COD][0] == 0
                and packets != headers(data)[1], "missing mixed bypass contrast")
        require(ours(p, folder, case, "baseline.j2c", "baseline") == expected,
                "mixed bypass baseline differs")
        details["baseline_sha256"] = sha256(baseline).hexdigest()
    return actual, other, details


def reader(p, path, name, folder, case, source="input.j2c", stem="peer"):
    if name == "opj_decompress":
        result = p.run([path, "-i", source, "-o", stem + ".pgx"], folder)
        if result.returncode:
            return None
        return pgx_set(folder, stem, case, opj=True)
    ext = "pfm" if case.signed else ("pgm" if len(case.planes) == 1 else "ppm")
    target = stem + "." + ext
    if name == "ojph_expand":
        args = [path, "-i", source, "-o", target]
    else:
        # '+' disables pixel format conversion, including silent clipping.
        fmt = "+gray" if ext == "pgm" else "+rgb24"
        args = [path, "-nostdin", "-v", "error", "-f", "j2k_pipe", "-c:v", "jpeg2000",
                "-i", source, "-pix_fmt", fmt, "-c:v", ext, "-f", "image2pipe", target]
    if p.run(args, folder).returncode:
        return None
    data = (folder / target).read_bytes()
    return read_pfm(data, case) if case.signed else read_pnm(data, case)


def disposition(case, actual, other):
    expected = case.expected or case.planes
    differences = metrics(expected, actual)
    if actual == other:
        status = "matches-control"
    elif case.measure:
        status = "measured"
    elif actual != expected:
        status = "discrepancy"
    else:
        status = "exact"
    return dict(result=status, planes=differences)


def try_reader(p, path, name, folder, case, other):
    if name == "ojph_expand" and not case.ht:
        return dict(result="unsupported", reason="HT only")
    if name == "ffmpeg" and case.signed:
        return dict(result="unavailable", reason="no signed native PGX or PFM route")
    if name == "ojph_expand" and case.feature == "table":
        return dict(result="unavailable", reason="peer terminated abnormally in calibration")
    actual = reader(p, path, name, folder, case, stem=name)
    answer = (disposition(case, actual, other) if actual is not None else
              dict(result="inconclusive", reason="decoder exited unsuccessfully"))
    if case.ht and case.feature == "bypass":
        plain = reader(p, path, name, folder, case, "baseline.j2c", name + "-baseline")
        answer["mixed_baseline"] = metrics(case.planes, plain) if plain else "refused"
    if actual is None:
        return answer
    if case.feature in ("dependency", "wavelet"):
        # Test substitution of the Part 1 inverse RCT for either signalled stage.
        y, u, v = case.planes
        g = tuple(x - (a+b-256)//4 for x, a, b in zip(y, u, v))
        r, b = [tuple(x+d-128 for x, d in zip(g, diff)) for diff in (v, u)]
        answer["plain_rct"] = metrics((r, g, b), actual)
    if name == "ojph_expand" and case.signed:
        require(other is not None, "cannot compare the omission control")
        plain = reader(p, path, name, folder, case, "control.j2c", "pre-nlt")
        if plain is None:
            return dict(result="inconclusive", reason="peer failed NLT omission control")
        if case.measure:
            answer["compared_with_emuella"] = metrics(pgx_set(folder, "ours", case), actual)
        answer["without_nlt"] = metrics(other, plain)
        answer["mapped_control"] = metrics((mapped(plain[0], case.bits),), actual)
        if not case.measure and plain != other:
            answer.update(result="inconclusive", reason="peer disagrees on pre-NLT samples")
    if name == "ojph_expand" and case.feature in ("kernel-real", "kernel-16"):
        # Diagnostic only. The altered step order need not meet normalisation.
        parts, tail = headers((folder / "input.j2c").read_bytes())
        atk = dict(parts)[ATK]
        first, second = (7, 12) if case.measure else (3, 9)
        swapped = replace(parts, ATK, atk[:first] + atk[second:] + atk[first:second])
        (folder / "reversed.j2c").write_bytes(assemble(swapped, tail))
        alt = reader(p, path, name, folder, case, "reversed.j2c", "reversed")
        answer["reversed_diagnostic"] = metrics(case.planes, alt) if alt else "refused"
    return answer


def openjph(p, path, case):
    folder = p.root / ("inbound-" + case.name)
    folder.mkdir()
    image = pfm(case)
    (folder / "source.pfm").write_bytes(image)
    if p.run([path, "-i", "source.pfm", "-o", "input.j2c", "-signed", "true",
              "-bit_depth", str(case.bits), "-num_decomps", "1", "-reversible", "true"],
             folder).returncode:
        return dict(result="inconclusive", reason="encoder exited unsuccessfully")
    data = (folder / "input.j2c").read_bytes()
    if NLT not in dict(headers(data)[0]):
        return dict(result="unsupported", reason="no NLT")
    actual, other, details = check_case(p, folder, case, data, inbound=True)
    return dict(**details, **disposition(case, actual, other), input_sha256=sha256(image).hexdigest())


def openjpeg(p, path):
    folder = p.root / "inbound-stages"
    folder.mkdir()
    image = f"P6\n{W} {H}\n255\n".encode() + bytes(x for pixel in zip(*RGB) for x in pixel)
    (folder / "source.ppm").write_bytes(image)
    (folder / "matrix.txt").write_text("0,1,0\n0,0,1\n1,0,0\n128,128,128\n", encoding="ascii")
    if p.run([path, "-i", "source.ppm", "-o", "input.j2c", "-n", "2", "-m", "matrix.txt",
              "-I"], folder).returncode:
        return dict(result="inconclusive", reason="encoder exited unsuccessfully")
    data = (folder / "input.j2c").read_bytes()
    parts, _ = headers(data)
    fields = dict(parts)
    info = dict(input_sha256=sha256(image).hexdigest(), sha256=sha256(data).hexdigest(),
                rsiz=int.from_bytes(fields[SIZ][:2]), markers=[t for t, _ in parts],
                transform=fields[COD][4])
    if not all(t in fields for t in (CBD, MCT, MCC, MCO)):
        return dict(**info, result="unsupported", reason="missing component stages")
    # A new writer needs its array, depth and order checked before qualification.
    actual = ours(p, folder, Case("stages", False, planes=RGB), "input.j2c", "ours")
    return dict(**info, result="inconclusive", reason="inspect new transform and domain",
                planes=metrics(RGB, actual) if actual else None)


def attempt(function, *args):
    try:
        return function(*args)
    except subprocess.TimeoutExpired:
        return dict(result="inconclusive", reason="timeout")
    except (ObservationError, OSError, KeyError, IndexError) as error:
        return dict(result="inconclusive", reason=str(error))


def run(p, tools, versions=None):
    def external(name, **row):
        p.record(supplied_version=versions.get(name) if versions else None, **row)

    for case in cases():
        folder = p.root / case.name
        folder.mkdir()
        data = generate(p, case, folder)
        actual, other, details = check_case(p, folder, case, data)
        if case.feature in ("kernel-16", "ads-explicit", "dfs-wide"):
            original = p.root / case.name.rsplit("-", 1)[0] / "input.j2c"
            packets = headers(data)[1]
            require(packets == headers(original.read_bytes())[1], "alternate header changed packets")
            details["packets_sha256"] = sha256(packets).hexdigest()
        details["source_sha256"] = [sha256(pgx(case, values)).hexdigest() for values in case.planes]
        details["settings"] = case.settings
        details["target"] = "authored" if case.expected else "source"
        route = "authored-header" if case.extra or case.feature == "dfs-wide" else "Emuella"
        p.record(**details, writer=route, reader="Emuella", result="self-check",
                 planes=metrics(case.expected or case.planes, actual))
        for name in ("opj_decompress", "ojph_expand", "ffmpeg"):
            observation = (attempt(try_reader, p, tools[name], name, folder, case, other)
                           if name in tools else dict(result="unavailable", reason="no executable"))
            external(name, **details, reader=name, writer=route, **observation)
        if case.ht and case.signed and not case.measure:
            name = "ojph_compress"
            observation = (attempt(openjph, p, tools[name], case)
                           if name in tools else dict(result="unavailable", reason="no executable"))
            observation["case"] = case.name
            external(name, writer=name, reader="Emuella", **observation)
    name = "opj_compress"
    observation = (attempt(openjpeg, p, tools[name])
                   if name in tools else dict(result="unavailable", reason="no executable"))
    external(name, case="matrix", writer=name, reader="Emuella", **observation)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    names = ("ojph_compress", "ojph_expand", "opj_compress", "opj_decompress", "ffmpeg")
    for name in names:
        parser.add_argument("--" + name.replace("_", "-"), nargs=2, metavar=("PATH", "VERSION"))
    args = parser.parse_args()
    selected = {name: getattr(args, name) for name in names if getattr(args, name)}
    tools = {name: Path(path) for name, (path, _) in selected.items()}
    with Probe(args.output, tools) as p:
        run(p, tools, {name: version for name, (_, version) in selected.items()})


if __name__ == "__main__":
    main()
