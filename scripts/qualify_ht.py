#!/usr/bin/env python3
"""Optional, bounded comparisons of native JPEG 2000 and HT samples."""

import argparse
from hashlib import sha256
from pathlib import Path
import re
import struct
import sys

sys.dont_write_bytecode = True

from interop_probe import Probe, ProbeError, compare  # noqa: E402


BIN = Path("/usr/bin")
TOOLS = {name: BIN / name for name in (
    "ffmpeg", "ojph_compress", "ojph_expand", "opj_compress", "opj_decompress",
)}
HT = "high-throughput"
W, H = 39, 35
TEXTURE = bytes((37*x + 71*y + 13*x*y) % 256 for y in range(H) for x in range(W))


def require(condition, message):
    if not condition:
        raise ProbeError(message)


def digest(data):
    return sha256(data).hexdigest()


def number(data):
    return int.from_bytes(data, "big")


def header(data):
    """Inspect the single-tile subset used here, never searching payload for markers."""
    require(data.startswith(b"\xff\x4f") and data.endswith(b"\xff\xd9"), "codestream extent")
    offset, segments = 2, {}
    while data[offset:offset+2] != b"\xff\x90":
        require(offset+4 <= len(data) and data[offset] == 0xFF, "marker prefix")
        marker, size = data[offset+1], number(data[offset+2:offset+4])
        require(marker in (0x51, 0x50, 0x52, 0x5C, 0x5D, 0x5E, 0x64)
                and marker not in segments and 2 <= size <= len(data)-offset-2, "main header")
        segments[marker] = data[offset+4:offset+2+size]
        if marker == 0x5C:
            qcd = offset+4
        offset += size+2
    require({0x51, 0x52, 0x5C} <= segments.keys()
            and data[offset+2:offset+6] == b"\0\x0a\0\0"
            and number(data[offset+6:offset+10]) == len(data)-offset-2
            and data[offset+12:offset+14] == b"\xff\x93", "single tile-part")
    return segments, qcd, data[offset+14:-2]


def inspect(data, shape, bits, style, level, *, order=0, precincts=b"", layers=1,
            origin=(0, 0), shift=0, lossy=False):
    segments, _, body = header(data)
    siz, cod, quant = (segments[m] for m in (0x51, 0x52, 0x5C))
    width, height = shape
    x, y = origin
    components = b"".join(bytes([(abs(b)-1) | (128 if b < 0 else 0), 1, 1]) for b in bits)
    require(siz == struct.pack(">H8IH", 0x4000 if style & 64 else 0, x+width, y+height,
                               x, y, x+width, y+height, 0, 0, len(bits))+components, "SIZ")
    require(cod[1:6] == bytes([order, 0, layers, 0, level])
            and cod[8:] == bytes([style, int(not lossy)])+precincts
            and cod[0] & 1 == bool(precincts), "COD")
    cap = segments.get(0x50, b"")
    require((cap[:4] == b"\0\2\0\0" and len(cap) == 6) if style & 64 else not cap, "CAP")
    require(segments.get(0x5E, b"") == (bytes([0, 0, shift]) if shift else b""), "RGN")
    require((lossy or 0x5D not in segments) and quant and quant[0] & 31 == (2 if lossy else 0)
            and len(quant) == 1 + (3*level+1) * (2 if lossy else 1), "QCD")
    return dict(shape=shape, origin=origin, bits=bits, cod=cod.hex(), qcd=quant.hex(),
                qcc=segments.get(0x5D, b"").hex(), cap=number(cap[4:]), shift=shift,
                sha256=digest(data)), body


def packets(body):
    """Our SOP/EPH controls delimit packet bodies, including empty ones."""
    first, *parts = body.split(b"\xff\x91")
    require(not first and parts, "missing SOP")
    result = []
    for i, part in enumerate(parts):
        require(part[:4] == struct.pack(">HH", 4, i) and part.count(b"\xff\x92") == 1,
                "packet boundaries")
        result.append(part[4:].split(b"\xff\x92"))
    return result


def split_guard(data, extra):
    """Move bits from every exponent to the guard field, preserving M per band."""
    segments, start, _ = header(data)
    q = segments[0x5C]
    require(len(q) > 1 and 0x5D not in segments and q[0] & 31 == 0 and (q[0] >> 5)+extra <= 7
            and extra > 0 and all(v >= 8*extra and not v & 7 for v in q[1:]), "QCD split")
    return data[:start]+bytes([q[0]+32*extra])+bytes(v-8*extra for v in q[1:])+data[start+len(q):]


def pgm(shape, payload):
    return ("P5\n%d %d\n255\n" % shape).encode()+payload


def pixels(data, shape, bits=8):
    """Only the P5 and big-endian PGX outputs of the selected programs."""
    head, _, payload = data.partition(b"\n")
    if head == b"P5":
        require(bits == 8 and data.startswith(pgm(shape, b"")), "PGM metadata")
        payload = data[len(pgm(shape, b"")):]
    else:
        match = re.fullmatch(rb"PG ML ([+-])\s*(\d+) (\d+) (\d+)", head)
        require(match and int(match[1]+match[2]) == bits
                and (int(match[3]), int(match[4])) == shape, "PGX metadata")
    code = {8: "B", -12: "h", 16: "H", 17: "I"}[bits]
    require(len(payload) == shape[0]*shape[1]*struct.calcsize(code), "plane extent")
    values = [v for v, in struct.iter_unpack(">"+code, payload)]
    bias = 1 << (abs(bits)-1) if bits < 0 else 0
    require(min(values) >= -bias and max(values)+bias < 1 << abs(bits), "sample range")
    return values


def write(p, name, data):
    (p.root/name).write_bytes(data)
    return name


def encode(p, name, args, source, tool=None):
    target = name+".j2k"
    argv = ([TOOLS[tool], *args, "-i", source, "-o", target] if tool else
            [p.codec, "encode", *args, *source, target])
    result = p.run(argv, p.root)
    require(result.returncode == 0, f"encode {name}")
    return (p.root/target).read_bytes()


def read(p, name, reader, meta, expected, *, suffix="j2k", first=False):
    """Read one plane at full precision. Only FFmpeg auto omits the input format."""
    source = name+"."+suffix
    tag = name+"-"+suffix+"-"+reader+("-first" if first else "")
    output = tag+".pgx"
    if reader == "emuella":
        args = [p.codec, "decode", "--components", "all",
                *(["--layers", "1"] if first else []), source, output]
    elif reader == "openjpeg":
        args = [TOOLS["opj_decompress"], *(["-l", "1"] if first else []),
                "-i", source, "-o", output]
        output = tag+"_0.pgx"
    elif reader == "openjph":
        output = tag+".pgm"
        args = [TOOLS["ojph_expand"], "-i", source, "-o", output]
    else:
        require(reader in ("ffmpeg", "auto"), "reader")
        args = [TOOLS["ffmpeg"], "-v", "error", *([] if reader == "auto" else ["-f", "j2k_pipe"]),
                "-c:v", "jpeg2000", "-i", source, "-pix_fmt", "+gray", "-c:v", "pgm",
                "-f", "image2pipe", "-"]
    result = p.run(args, p.root)
    row = dict(case=name, reader=reader, format=suffix, first=first, **meta)
    if result.returncode:
        p.record(**row, status="no-decode", exit=result.returncode)
        return None
    data = result.stdout if args[0] == TOOLS["ffmpeg"] else (p.root/output).read_bytes()
    values = pixels(data, meta["shape"], meta["bits"][0])
    metrics = compare(expected, values)
    status = "measurement" if first else "different" if metrics["peak"] else "exact"
    p.record(**row, status=status, metrics=metrics, diagnostic=bool(result.stderr.strip()))
    return values


def capacity(p):
    # Flat 2x2 LL at either depth. Higher bands, when present, are zero.
    cleanup = {}
    for level in (0, 1):
        shape = (2 << level,)*2
        for coeff in (-63, -64, -65, 65):
            base = f"ll{level}-{coeff:+d}"
            samples = bytes([128+coeff]) * (shape[0]*shape[1])
            src = write(p, base+".pgm", pgm(shape, samples))
            for guard in (0, 1):
                wrapper = base+f"-seed{guard}.jph"
                result = p.run([p.codec, "encode", "--levels", str(level), "--sop", "--eph",
                                "--guard-bits", str(guard), src, wrapper], p.root)
                require(not result.returncode, "HT seed")
                data = (p.root/wrapper).read_bytes()
                prefix, box, seed = data.partition(b"jp2c")
                require(box and number(prefix[-4:]) == len(seed)+8
                        and data[16:24] == b"ftypjph ", "JPH codestream")
                for extra in ((1, 2) if guard == 0 else (1,)):
                    stream = split_guard(seed, extra)
                    m = 7+guard
                    name = f"{base}-e{8-extra}-g{guard+extra}"
                    meta, body = inspect(stream, shape, [8], 64, level)
                    parts = packets(body)
                    # Packet present, first inclusion, then the one-node zero-plane tree.
                    header_bits = "".join(f"{byte:08b}" for byte in parts[0][0])
                    expected = bytes([32*(guard+extra), 8*(8-extra)]
                                     + ([8*(9-extra)]*2+[8*(10-extra)] if level else []))
                    require(meta["qcd"] == expected.hex() and meta["cap"] == max(0, m+2*level-8)
                            and len(parts) == level+1 and header_bits.startswith("11"+"0"*(m-1)+"10")
                            and all(not part[1] for part in parts[1:]), "LL signalling")
                    block = parts[0][1]
                    require(block and cleanup.setdefault(coeff, block) == block, "cleanup changed")
                    write(p, name+".j2k", stream)
                    wrapped = prefix+box+stream
                    write(p, name+".jph", wrapped)
                    meta.update(writer="emuella-qcd-split", coefficient=coeff, M=m, S_skip=m-1,
                                cleanup=digest(block), input=digest((p.root/src).read_bytes()),
                                jph=digest(wrapped))
                    for reader in ("emuella", "openjpeg", "openjph", "ffmpeg"):
                        read(p, name, reader, meta, samples)
                    read(p, name, "ffmpeg", meta, samples, suffix="jph")
                    if coeff == -65:
                        for suffix in ("j2k", "jph"):
                            read(p, name, "auto", meta, samples, suffix=suffix)


def mixed_kinds(mixed, ht, classic):
    kinds = []
    for actual, left, right in zip(mixed, ht, classic, strict=True):
        require(left != right and actual in (left, right) and actual, "mixed block identity")
        kinds.append("ht" if actual == left else "classic")
    require(len(set(kinds)) == 2, "only one kind of block")
    return kinds


def layer_control(parts, multiple):
    # One block, first inclusion, one cleanup. On its second contribution the
    # first two bits say present and included. The pass count then distinguishes
    # two refinement passes from a contribution extending into another set.
    require(len(parts) == 2 and all(payload for _, payload in parts), "missing layer contribution")
    first, second = (h for h, _ in parts)
    require(first and second and re.match("110*10", f"{number(first):0{8*len(first)}b}"),
            "first cleanup")
    require((second[0] >> 4) == (0b1111 if multiple else 0b1110), "second contribution")


def structures(p):
    def case(name, coder=HT, *, shape=(W, H), samples=TEXTURE, options="", style=None,
             level=0, layers=1, order=0, origin=(0, 0), precincts=b"", shift=0):
        src = write(p, name+".pgm", pgm(shape, samples))
        args = ["--coder", coder, "--levels", str(level), "--sop", "--eph", *options.split()]
        stream = encode(p, name, args, [src])
        if style is None:
            style = 64 if coder == HT else 0
        meta, body = inspect(stream, shape, [8], style, level, layers=layers, order=order,
                             origin=origin, precincts=precincts, shift=shift)
        parts = packets(body)
        payloads = [payload for _, payload in parts]
        meta.update(writer="emuella", input=digest((p.root/src).read_bytes()),
                    bodies=[digest(b) for b in payloads])
        if layers == 2:
            layer_control(parts, name == "sets")
            prefix = read(p, name, "emuella", meta, samples, first=True)
            require(prefix and bytes(prefix) != samples and len(set(prefix)) > 1, "empty prefix")
            read(p, name, "openjpeg", meta, prefix, first=True)
            # Leave the packet payloads intact and check whether EPH accounts
            # for a refusal. Never infer a valid decode from process success.
            args.remove("--eph")
            other = name+"-no-eph"
            alternate = encode(p, other, args, [src])
            observed, raw = inspect(alternate, shape, [8], style, level, layers=2)
            require(raw == body.replace(b"\xff\x92", b""), "changed contributions without EPH")
            observed.update(writer="emuella", input=meta["input"])
            read(p, other, "openjpeg", observed, samples)
        for reader in ("emuella", "openjpeg", "ffmpeg", "openjph"):
            if reader != "openjph" or style & 64:
                read(p, name, reader, meta, samples)
        return meta, payloads

    for coder in ("classic", HT):
        name = "part1" if coder == "classic" else "ht"
        _, plain = case(name, coder)
        roi, marked = case(name+"-region", coder, options="--roi 2,3,12,13",
                           shift=10 if coder == HT else 9)
        require(plain != marked and bool(roi["cap"] & 0x1000) == (coder == HT), "ROI ignored")
        opts = "--origin 15,0"
        off = dict(level=1, origin=(15, 0))
        case(name+"-large", coder, order=3, options=opts+" --progression pcrl", **off)
        opts += " --precincts 8x8"
        _, lrcp = case(name+"-lrcp", coder, options=opts, precincts=b"33", **off)
        _, pcrl = case(name+"-pcrl", coder, order=3, options=opts+" --progression pcrl",
                       precincts=b"33", **off)
        require(len(lrcp) == 39 and lrcp != pcrl and sorted(lrcp) == sorted(pcrl), "packet order")

    blocks = []
    for coder, style in ((HT, 64), ("classic", 32), ("mixed", 224)):
        options = "--precincts 4x4 --code-block 4x4" + (" --style segmentation" if style & 32 else "")
        meta, bodies = case("blocks-"+coder, coder, options=options, style=style, shape=(32, 4),
                            samples=bytes((37*x+71*y+13*x*y) % 256 for y in range(4) for x in range(32)),
                            precincts=b"\x22")
        require(len(bodies) == 8 and meta["cod"][12:16] == "0000", "one block per precinct")
        blocks.append(bodies)
    require(meta["cap"] >> 14 == 3, "mixed capability")
    p.record(case="blocks-mixed", kinds=mixed_kinds(blocks[2], blocks[0], blocks[1]))

    # No isolated magnitude-one index can force the refinement case back to cleanup.
    samples = bytes(128 if n in (127, 129) else n for n in TEXTURE)
    for name, args in (("split", "--ht-passes refinement --passes 1,all"), ("sets", "--bytes 450,all")):
        meta, _ = case(name, options=args, layers=2, samples=samples)
        require(bool(meta["cap"] & 0x2000) == (name == "sets") and meta["cod"][12:16] == "0404",
                "HT set declaration or block size")


def exchange(p):
    shape = W, H
    signed = [(17*(37*x+71*y+13*x*y)) % 4096-2048 for y in range(H) for x in range(W)]
    raw = struct.pack(f">{len(signed)}h", *signed)
    pgx = write(p, "signed.pgx", b"PG ML - 12 39 35\n"+raw)
    for name, coder in (("signed-part1", "classic"), ("signed-ht", HT)):
        stream = encode(p, name, ["--levels", "1", "--coder", coder], [pgx])
        meta, _ = inspect(stream, shape, [-12], 64 if coder == HT else 0, 1)
        meta.update(writer="emuella", input=digest((p.root/pgx).read_bytes()))
        for reader in ("emuella", "openjpeg"):
            read(p, name, reader, meta, signed)

    pgm_name = write(p, "grid.pgm", pgm(shape, TEXTURE))
    for name, args, source, bits, samples in (
        ("opj_compress", "-n 2 -p CPRL -c [8,8],[8,8] -F 39,35,1,12,s",
         write(p, "grid.raw", raw), -12, signed),
        ("ojph_compress", "-reversible true -num_decomps 1 -prog_order CPRL -precincts {8,8}",
         pgm_name, 8, TEXTURE),
    ):
        stream = encode(p, name, args.split(), source, name)
        meta, _ = inspect(stream, shape, [bits], 64 if bits == 8 else 0, 1, order=4, precincts=b"33")
        version = re.search(rb"\d+\.\d+\.\d+", header(stream)[0].get(0x64, b""))
        require(version, "missing writer version in COM")
        meta.update(writer=name, version=version[0].decode(), input=digest((p.root/source).read_bytes()))
        read(p, name, "emuella", meta, samples)


def alignment(expected, plane, width):
    """Count differences above one on common extents, without wrapping at edges."""
    require(len(plane) == 2*len(expected), "16-bit plane extent")
    counts = {}
    for order in ("little", "big"):
        counts[order] = {}
        for offset in (-2*width, -2, -1, 0, 1, 2, 2*width):
            pairs = [(v, int.from_bytes(plane[j:j+2], order))
                     for i, v in enumerate(expected) if 0 <= (j := 2*i+offset) <= len(plane)-2]
            counts[order][offset] = [sum(abs(x-y) > 1 for x, y in pairs), len(pairs)]
    return counts


def irreversible(p):
    for depth in (16, 17):
        bits = [16, depth, 16]
        name = f"steps-{depth}"
        inputs = []
        for c, b in enumerate(bits):
            # Exercise both endpoints and make plane substitution visible.
            top = (1 << b)-1
            samples = [39*(173*x+5917*y+119*x*y+977*c) & top for y in range(H) for x in range(W)]
            samples[::5] = [0]*len(samples[::5])
            samples[1::5] = [top]*len(samples[1::5])
            payload = struct.pack(f">{W*H}"+("H" if b == 16 else "I"), *samples)
            inputs.append(write(p, f"{name}-{c}.pgx", f"PG ML + {b} {W} {H}\n".encode()+payload))
        options = ["--levels", "1", "--coder", HT, "--steps", "14:0,15:0,15:0,16:0"]
        if depth == 17:
            options += ["--component", "1", "--steps", "15:0,16:0,16:0,17:0"]
        stream = encode(p, name, options, inputs)
        meta, _ = inspect(stream, (W, H), bits, 64, 1, lossy=True)
        require(meta["qcd"] == "627000780078008000"
                and meta["qcc"] == ("01627800800080008800" if depth == 17 else ""), "steps")
        meta.update(writer="emuella", input=[digest((p.root/f).read_bytes()) for f in inputs])
        src = name+".j2k"
        for reader, cmd in (
            ("emuella", [p.codec, "decode", "--components", "all", src, name+".pgx"]),
            ("openjpeg", [TOOLS["opj_decompress"], "-i", src, "-o", name+"-op.pgx"]),
            ("openjph", [TOOLS["ojph_expand"], "-i", src, "-o", name+".yuv"]),
        ):
            if p.run(cmd, p.root).returncode:
                p.record(case=name, reader=reader, status="no-decode", **meta)
                require(reader != "emuella", "missing reference")
                continue
            if reader == "openjph":
                data = (p.root/(name+".yuv")).read_bytes()
                require(len(data) == W*H*6, "three 16-bit planes")
            for c, b in enumerate(bits):
                if reader == "openjph":
                    if b > 16:
                        p.record(case=name, reader=reader, component=c, status="unsupported-width", **meta)
                        continue
                    values = struct.unpack_from(f"<{W*H}H", data, 2*W*H*c)
                else:
                    tag = name if reader == "emuella" else name+"-op"
                    values = pixels((p.root/f"{tag}_{c}.pgx").read_bytes(), (W, H), b)
                ref = inputs[c] if reader == "emuella" else f"{name}_{c}.pgx"
                expected = pixels((p.root/ref).read_bytes(), (W, H), b)
                layout = {}
                if reader == "openjph":
                    plane = data[2*W*H*c:2*W*H*(c+1)]
                    layout = dict(alignment=alignment(expected, plane, W),
                                  full_to_zero=sum(x == 65535 and y == 0 for x, y in zip(expected, values)))
                p.record(case=name, reader=reader, component=c, status="measurement", reference=ref,
                         metrics=compare(expected, values), **layout, **meta)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new private output directory outside this checkout")
    args = parser.parse_args()
    with Probe(args.output, TOOLS) as p:
        version = p.run([TOOLS["ffmpeg"], "-version"], p.root)
        require(not version.returncode, "FFmpeg version")
        p.record(ffmpeg=version.stdout.split()[2].decode())
        capacity(p)
        structures(p)
        exchange(p)
        irreversible(p)


if __name__ == "__main__":
    main()
