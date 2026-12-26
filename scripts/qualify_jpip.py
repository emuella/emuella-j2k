#!/usr/bin/env python3
"""Optional, isolated JPIP peer comparisons. See docs/jpip-qualification.md."""

from __future__ import annotations

import argparse
from contextlib import contextmanager
from dataclasses import dataclass, field
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import re
import select
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import parse_qsl

from interop_probe import Probe, ProbeError, compare, layer2

HOST = "127.0.0.1"
PORT = 31000
TARGET = "grey.jpc"
JAVA = Path("/usr/bin/java").resolve()
WRAPPER = Path("/usr/bin/bwrap")
JARS = {
    "CADIClient.jar": "d4c42cbdce552912d0ff45de44c06e305b16ff5ef66942f8150b9d422f16ee3b",
    "CADIServer.jar": "81148ebcc4d687e80b6e2e5ecec0a256867d7206ed1155fe78024a751b8e53b9",
}
SOURCE = bytes((37 * x + 71 * y + 13 * x * y) % 256 for y in range(35) for x in range(39))
FULL = "fsiz=39,35&layers=3"


def require(ok, why):
    if not ok:
        raise ProbeError(why)


def take(stream, size):
    data = stream.read(size)
    require(len(data) == size, "short field or body")
    return data


def number(stream, first=None):
    # The first byte of a Bin-ID has only four bits of the identifier.
    value = 0
    for _ in range(10):
        byte = first if first is not None else take(stream, 1)[0]
        value = value * 128 + (byte & (15 if first is not None else 127))
        require(value < 1 << 64, "oversized integer")
        if not byte & 128:
            return value
        first = None
    raise ProbeError("unterminated integer")


@dataclass
class Cache:
    bins: dict[tuple[int, int], bytes] = field(default_factory=dict)
    complete: set[tuple[int, int]] = field(default_factory=set)

    def absorb(self, body, form, limit):
        """Require contiguous new data for this experiment's simple windows."""
        stream = BytesIO(body)
        cls = cs = 0
        messages = []
        before = sum(map(len, self.bins.values()))
        while True:
            offset = stream.tell()
            first = take(stream, 1)[0]
            if first == 0:
                reason = take(stream, 1)[0]
                take(stream, number(stream))
                require(not stream.read(), "data after EOR")
                require(offset <= limit, "response exceeds len")
                size = sum(map(len, self.bins.values()))
                return dict(
                    eor=reason,
                    data_bytes=offset,
                    messages=messages,
                    cache_bytes=size,
                    added=size - before,
                )
            mode = (first >> 5) & 3
            require(mode, "reserved Bin-ID")
            index = number(stream, first)
            if mode >= 2:
                cls = number(stream)
            if mode == 3:
                cs = number(stream)
            start, length = number(stream), number(stream)
            require(
                cs == 0 and cls in ((0, 1, 2, 6, 8) if form == "jpp" else (4, 5, 6, 8)),
                "unexpected codestream or class",
            )
            key = (cls & ~1, index)
            previous = self.bins.get(key, b"")
            require(key not in self.complete and start == len(previous), "bin overlap or gap")
            aux = number(stream) if cls & 1 else None
            self.bins[key] = previous + take(stream, length)
            final = bool(first & 16)
            if final:
                self.complete.add(key)
            messages.append([cls, index, start, length, final, aux])


def head(stream):
    first = stream.readline()
    require(first.endswith(b"\r\n"), "missing HTTP start line")
    headers = {}
    while (line := stream.readline()) != b"\r\n":
        key, sep, value = line.partition(b":")
        key = key.lower()
        require(sep and line.endswith(b"\r\n") and key not in headers, "bad HTTP field")
        headers[key] = value.strip()
    return first[:-2], headers


def chunks(stream, headers):
    """Only the HTTP framing in this probe is admitted."""
    if b"transfer-encoding" not in headers:
        require(headers.get(b"content-length", b"0") == b"0", "unexpected content length")
        return b""
    require(
        headers[b"transfer-encoding"] == b"chunked" and b"content-length" not in headers,
        "ambiguous framing",
    )
    body = bytearray()
    while True:
        line = stream.readline()
        require(re.fullmatch(rb"[a-fA-F0-9]{1,8}\r\n", line), "invalid chunk length")
        length = int(line, 16)
        body.extend(take(stream, length))
        require(take(stream, 2) == b"\r\n", "truncated chunk")
        if length == 0:
            return bytes(body)


def observe(requests, responses, form="jpp", *, port=31001, discovery_header=None):
    """Read the captured streams independently, including HTTP overhead."""
    incoming, outgoing = BytesIO(requests), BytesIO(responses)
    cache = Cache()
    rows = []
    tid = cid = None
    path = "/" + TARGET
    while incoming.tell() < len(requests):
        start = incoming.tell()
        first, headers = head(incoming)
        require(first.startswith(b"GET ") and first.endswith(b" HTTP/1.1"), "unexpected method")
        authority = HOST if port == 80 else f"{HOST}:{port}"
        require(headers.get(b"host") == authority.encode(), "unexpected Host")
        url, _, raw = first.split()[1].decode("ascii").partition("?")
        pairs = parse_qsl(raw, strict_parsing=True)
        query = dict(pairs)
        require(url == path and len(query) == len(pairs), "wrong target or repeated query field")
        require(query.get("cid") == cid, "unexpected channel")
        closing = "cclose" in query
        if closing:
            require(cid and query == {"cid": cid, "cclose": "*", "len": "0"}, "wrong close")
        else:
            require(
                query.get("type") == form + "-stream"
                and headers.get(b"accept") == f"image/{form}-stream".encode(),
                "wrong stream",
            )
            require(query.get("tid") == (tid or "0"), "target identifier changed")
        pos = outgoing.tell()
        if closing and pos == len(responses):
            rows.append(
                dict(close=True, status=None, wire_bytes=0, request_bytes=incoming.tell() - start)
            )
            break
        status_line, fields = head(outgoing)
        status = int(status_line.split()[1])
        row = dict(
            status=status,
            request_bytes=incoming.tell() - start,
            query={k: v for k, v in pairs if k not in ("cid", "tid")},
        )
        rows.append(row)
        if closing or status != 200:
            row.update(close=closing, wire_bytes=outgoing.tell() - pos)
            # close() only reads the response head.
            if incoming.tell() == len(requests):
                row["unread_bytes"] = len(outgoing.read())
            continue
        current = fields.get(b"jpip-tid", b"").decode("ascii") or tid
        require(current and current != "0" and (not tid or tid == current), "bad JPIP-tid")
        tid = current
        if "cnew" in query:
            new = dict(pair.split("=", 1) for pair in fields[b"jpip-cnew"].decode().split(","))
            require(new["transport"] == "http" and new["cid"] and not cid, "bad channel")
            cid = new["cid"]
            path = "/" + new.get("path", TARGET)
        else:
            require(b"jpip-cnew" not in fields, "unexpected grant")
        row["session"] = bool(cid)
        row["served"] = {
            name: fields[b"jpip-" + name.encode()].decode("ascii")
            for name in ("fsiz", "roff", "rsiz", "layers", "comps", "stream", "quality")
            if b"jpip-" + name.encode() in fields
        }
        if fields.get(b"content-type") != f"image/{form}-stream".encode():
            row["wrong_type"] = (
                "jpp" if fields.get(b"content-type") == b"image/jpp-stream" else "other"
            )
            row["wire_bytes"] = outgoing.tell() - pos
            row["unread_bytes"] = len(outgoing.read())
            break
        body = chunks(outgoing, fields)
        if not cid:
            cache = Cache()
        row["wire_bytes"] = outgoing.tell() - pos
        row.update(cache.absorb(body, form, int(query.get("len", 1 << 30))))
        if discovery_header is not None and len(rows) == 1:
            require(
                cache.bins == {(6, 0): discovery_header, (8, 0): b""}
                and cache.complete == cache.bins.keys(),
                "wrong discovery bins",
            )
    require(rows and not incoming.read() and not outgoing.read(), "unpaired HTTP exchange")
    return rows, cache


@contextmanager
def server(command):
    with subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            # Poll the private network namespace instead of sending a probe
            # request, which would itself change the observed workload.
            until = time.monotonic() + 4
            while True:
                require(proc.poll() is None, "server exited at startup")
                if any(
                    line.split()[1].endswith(f":{PORT:04X}") and line.split()[3] == "0A"
                    for table in ("tcp", "tcp6")
                    if Path("/proc/net", table).exists()
                    for line in Path("/proc/net", table).read_text().splitlines()[1:]
                ):
                    break
                require(time.monotonic() < until, "server startup timeout")
                time.sleep(0.02)
            yield
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()


def exchange(command, port):
    """Pass serial connections through unchanged. Keep bytes in memory."""
    require([name for _, name in socket.if_nameindex()] == ["lo"], "need isolated loopback")
    with (
        socket.create_server((HOST, port)) as listener,
        subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc,
    ):
        try:
            until = time.monotonic() + 8
            requests, responses = bytearray(), bytearray()
            while proc.poll() is None:
                require(time.monotonic() < until, "connection timeout")
                if not select.select([listener], [], [], 0.025)[0]:
                    continue
                client, _ = listener.accept()
                with client, socket.create_connection((HOST, PORT), timeout=2) as peer:
                    client.settimeout(2)
                    while True:
                        left = until - time.monotonic()
                        ready = select.select([client, peer], [], [], max(0, left))[0]
                        require(left > 0 and ready, "relay timeout")
                        src = ready[0]
                        try:
                            data = src.recv(65536)
                        except ConnectionResetError:
                            break
                        if not data:
                            break
                        (requests if src is client else responses).extend(data)
                        require(len(requests) + len(responses) <= 1 << 20, "relay limit")
                        try:
                            (peer if src is client else client).sendall(data)
                        except (ConnectionResetError, BrokenPipeError):
                            break
            out, err = proc.communicate(timeout=2)
            return proc.returncode, out, err, requests, responses
        finally:
            if proc.poll() is None:
                proc.kill()


def codec(*args):
    result = subprocess.run(["/codec", *args], capture_output=True, timeout=5)
    require(result.returncode == 0, f"codec failed at {args[0]}")


def frame(data, width, height):
    header = f"P5\n{width} {height}\n255\n".encode()
    require(
        data.startswith(header) and len(data) == len(header) + width * height,
        "wrong PGM geometry, precision or extent",
    )
    return data[len(header) :]


def decode(source, width, height, *options):
    codec("decode", "--force", *options, source, "reference.pgm")
    return frame(Path("reference.pgm").read_bytes(), width, height)


def crop(x, y, width, height):
    return b"".join(SOURCE[39 * j + x : 39 * j + x + width] for j in range(y, y + height))


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fixture(default=False):
    """One tile and component, LRCP, one precinct at each of two resolutions."""
    Path("grey.pgm").write_bytes(b"P5\n39 35\n255\n" + SOURCE)
    options = ["--levels", "1", "--passes", "1,7,all"]
    if not default:
        options += ["--style", "terminate"]
    codec("encode", *options, "grey.pgm", TARGET)
    target = Path(TARGET).read_bytes()
    require(
        target[:4] == b"\xffO\xffQ"
        and target[4:8] == b"\x00)\x00\x00"
        and target[8:16] == bytes.fromhex("0000002700000023")
        and target[40:45] == b"\x00\x01\x07\x01\x01",
        "unexpected SIZ",
    )
    require(
        target[45:57] == bytes.fromhex("ff52000c0000000300010404")
        and target[57:59] == bytes([0 if default else 4, 1]),
        "unexpected COD",
    )
    require(
        target[68:70] == b"\xff\x90"
        and target[80:82] == b"\xff\x93"
        and target[-2:] == b"\xff\xd9",
        "unexpected tile layout",
    )
    # The packet-length marker belongs only to a separate measuring encode.
    # Its entropy bytes must be identical before it can identify the packets.
    codec("encode", *options, "--plt", "grey.pgm", "lengths.jpc")
    indexed = Path("lengths.jpc").read_bytes()
    end = 82 + int.from_bytes(indexed[82:84], "big")
    require(
        indexed[80:82] == b"\xffX" and indexed[84] == 0 and indexed[end:] == target[80:],
        "PLT did not describe target data",
    )
    sizes = BytesIO(indexed[85:end])
    payload = BytesIO(target[82:-2])
    packets = [take(payload, number(sizes)) for _ in range(6)]
    require(not sizes.read() and not payload.read() and all(packets), "wrong packet inventory")
    return target, packets


def packet_bins(packets, layers=3, reduce=False):
    return {(0, i): b"".join(packets[i : 2 * layers : 2]) for i in range(1 if reduce else 2)}


def exact_bins(cache, target, packets, *, layers=3, reduce=False, form="jpp", partial=False):
    wanted = {(8, 0): b"", (6, 0): target[:68]}
    if form == "jpp":
        wanted[(2, 0)] = b""
        wanted.update(packet_bins(packets, layers, reduce))
    else:
        wanted[(4, 0)] = target[68:-2]
    if partial:
        require(
            cache.bins != wanted
            and (6, 0) in cache.complete
            and any(data for (kind, _), data in cache.bins.items() if kind == 0)
            and cache.bins.keys() <= wanted.keys()
            and all(
                wanted[k].startswith(data) and (k in cache.complete) == (data == wanted[k])
                for k, data in cache.bins.items()
            ),
            "wrong partial bin data",
        )
    else:
        require(cache.bins == wanted, "wrong bin bytes or coverage")
        require(
            cache.complete == {k for k in wanted if k[0] != 0 or layers == 3},
            "incorrect final-bin flags",
        )


def measure(expected, actual):
    if len(expected) != len(actual):
        return dict(status="wrong extent", expected_bytes=len(expected), actual_bytes=len(actual))
    metrics = compare(expected, actual)
    return dict(status="exact" if not metrics["mismatches"] else "different", **metrics)


def cadi_client(
    name, target, packets, expected, *, region=None, reduce=False, layers=3, limit=None
):
    size = (20, 18) if reduce else (39, 35)
    x, y, w, h = region or (0, 0, *size)
    args = [
        str(JAVA),
        "-jar",
        "/CADIClient.jar",
        "-s",
        HOST,
        "-p",
        "80",
        "-t",
        TARGET,
        "-o",
        f"{name}.raw",
        "-og",
        "1",
        "0",
        "-fs",
        *map(str, size),
        "-ro",
        str(x),
        str(y),
        "-rs",
        str(w),
        str(h),
        "-cs",
        "0",
        "-ly",
        str(layers),
    ]
    if limit:
        args.extend(["-ml", str(limit)])
    code, _, _, requests, responses = exchange(args, 80)
    rows, cache = observe(requests, responses, port=80, discovery_header=target[:68])
    require(
        code == 0 and len(rows) == 2 and not any(r["session"] for r in rows),
        "expected stateless discovery and data",
    )
    initial = {"type": "jpp-stream"}
    if limit:
        initial["len"] = str(limit)
    window = dict(
        initial,
        fsiz=f"{size[0]},{size[1]},round-down",
        roff=f"{x},{y}",
        rsiz=f"{w},{h}",
        comps="0-0",
        layers=str(layers),
    )
    require(
        rows[0]["query"] == initial
        and rows[0]["eor"] == 2
        and rows[1]["query"] == window
        and not rows[1]["served"]
        and rows[1]["eor"] == (4 if limit else 2),
        "requested or served window differs",
    )
    exact_bins(cache, target, packets, layers=layers, reduce=reduce, partial=bool(limit))
    actual = Path(f"{name}.raw").read_bytes()
    if limit:
        require(len(actual) == len(SOURCE), "wrong extent for byte-limited display")
        result = dict(status="partial display", versus_full=compare(SOURCE, actual))
    else:
        result = measure(expected, actual)
    return dict(case=name, client=args, exchanges=rows, wire="verified", pixels=result)


def counters(stderr, rows, windows, form="jpp"):
    """Verify explicit windows, continuation after byte limits and accounting."""
    require(rows[-1].get("close"), "missing close request")
    sent = wire = index = 0
    expected = []
    for row in rows[:-1]:
        require(index < len(windows), "unexpected request")
        query = dict(parse_qsl(windows[index], strict_parsing=True))
        if not sent:
            query["cnew"] = "http"
        require(
            row["session"] and row["query"] == dict(query, type=form + "-stream"),
            "wrong requested window",
        )
        for key in ("roff", "rsiz", "layers", "fsiz", "comps", "stream"):
            if key in row["served"]:
                default = {"roff": "0,0", "rsiz": query["fsiz"], "stream": "0", "comps": "0"}
                require(row["served"][key] == query.get(key, default.get(key)), "window changed")
        sent += 1
        wire += row["wire_bytes"]
        expected.append(f"{sent} {wire} {row['cache_bytes']} {row['eor']}".encode())
        require(row["eor"] in (1, 2, 4), "incomplete or unexpected EOR")
        if row["eor"] != 4:
            index += 1
    require(
        index == len(windows) and stderr.splitlines()[:sent] == expected,
        "client and observer disagree",
    )


def session(form, target, packets, cadi):
    # CADI only accepts the Host field here without an explicit port.
    port = 80 if cadi else 31001
    windows = [FULL + "&len=4096"] if cadi else [FULL + "&len=512"] * 2
    args = ["/qualify", str(port), form, TARGET, *windows]
    code, out, err, requests, responses = exchange(args, port)
    rows, cache = observe(requests, responses, form, port=port)
    require(
        rows[0]["query"] == dict(parse_qsl(windows[0]), cnew="http", type=form + "-stream"),
        "unexpected opening request",
    )
    result = dict(case=form, client=args, exchanges=rows)
    if cadi and form == "jpt":
        require(code and not out and rows[0].get("wrong_type") == "jpp", "unexpected JPT result")
        return dict(result, wire="wrong stream type", pixels=None)
    counters(err, rows, windows, form)
    require(rows[-1]["status"] == 200, "unconfirmed close")
    require(cadi or len(err.splitlines()) == len(rows) - 1, "unexpected client report")
    if cadi:
        # Compare even the bytes of the anomalous tile-header bin. Removing
        # those bytes here would invalidate the independent observation.
        require(
            code
            and not out
            and b"a header data-bin holds more" in err
            and cache.bins
            == {(8, 0): b"", (6, 0): target[:68], (2, 0): target[70:80], **packet_bins(packets)}
            and cache.complete == cache.bins.keys(),
            "unexpected CADI reconstruction",
        )
        return dict(result, wire="bare SOT fields in tile header", pixels=None)
    require(
        not code and rows[0]["eor"] == 4 and not rows[-2]["messages"],
        "missing continuation or repeated data",
    )
    exact_bins(cache, target, packets, form=form)
    Path("rebuilt.jpc").write_bytes(out)
    return dict(result, wire="self-check", pixels=measure(SOURCE, decode("rebuilt.jpc", 39, 35)))


def discovery(port):
    address = HOST if port == 80 else f"{HOST}:{port}"
    args = ["/codec", "fetch", f"http://{address}/{TARGET}", "out.pgm", "--max-time", "4"]
    code, _, _, requests, responses = exchange(args, port)
    rows, _ = observe(requests, responses, port=port)
    require(
        code
        and not Path("out.pgm").exists()
        and rows[0]["query"] == dict(cnew="http", type="jpp-stream", len="1048576"),
        "unexpected discovery result",
    )
    require(
        [r["status"] for r in rows] == ([200, 400, 200] if port == 80 else [400]),
        "unexpected HTTP status",
    )
    if port == 80:
        require(
            rows[0]["session"]
            and rows[0]["eor"] == 2
            and rows[-1]["close"]
            and rows[1]["query"]["fsiz"] == "39,35",
            "unexpected discovery sequence",
        )
    return dict(case="discovery", client=args, exchanges=rows, wire="refused", pixels=None)


def isolated():
    require([name for _, name in socket.if_nameindex()] == ["lo"], "need isolated loopback")
    serve = ["/codec", "serve", TARGET, "--port", str(PORT), "--ignore-input"]
    peer = [str(JAVA), "-jar", "/CADIServer.jar", "-nt", "1", "-ll", "4", "-p", str(PORT)]
    for default in (False, True):
        with tempfile.TemporaryDirectory() as folder:
            os.chdir(folder)
            target, packets = fixture(default)
            identity = dict(
                target_sha256=digest(target), style="default" if default else "terminate"
            )

            def emit(row, command=serve):
                print(json.dumps(dict(row, server=command, **identity)), flush=True)

            with server(serve):
                emit(cadi_client("whole", target, packets, SOURCE))
                if default:
                    # A second local decoder reads the exact target served.
                    cmd = ["/usr/bin/opj_decompress", "-i", TARGET, "-o", "other.pgm"]
                    proc = subprocess.run(cmd, capture_output=True, timeout=5)
                    require(not proc.returncode, "second decoder failed")
                    data = Path("other.pgm").read_bytes()
                    require(data.startswith(b"P5\n#OpenJPEG-2.5.4\n"), "unexpected decoder")
                    pgm = b"P5\n" + data.split(b"\n", 2)[2]
                    emit(
                        dict(
                            case="decoder control",
                            client=cmd,
                            pixels=measure(SOURCE, frame(pgm, 39, 35)),
                        ),
                        None,
                    )
                    continue
                for x, y in ((0, 0), (5, 9)):
                    emit(
                        cadi_client(
                            f"window-{x}-{y}",
                            target,
                            packets,
                            crop(x, y, 19, 13),
                            region=(x, y, 19, 13),
                        )
                    )
                for name, w, h, options, kwargs in (
                    ("reduced", 20, 18, ["--reduce", "1"], dict(reduce=True)),
                    ("first-layer", 39, 35, ["--layers", "1"], dict(layers=1)),
                ):
                    expected = decode(TARGET, w, h, *options)
                    emit(
                        dict(
                            cadi_client(name, target, packets, expected, **kwargs),
                            reference_sha256=digest(expected),
                            reference_options=options,
                        )
                    )
                emit(cadi_client("limited", target, packets, None, limit=512))
                for form in ("jpp", "jpt"):
                    emit(session(form, target, packets, False))
            with server(peer):
                for port in (31001, 80):
                    emit(discovery(port), peer)
                for form in ("jpp", "jpt"):
                    emit(session(form, target, packets, True), peer)


@contextmanager
def example(probe):
    """Build the small explicit-window driver from the same committed tree."""
    build = layer2.build
    source = build.Source.read(layer2.ROOT)
    env = build.build_environment(source)
    with tempfile.TemporaryDirectory(dir=probe.root) as tmp:
        export, target = Path(tmp, "src"), Path(tmp, "build")
        export.mkdir()
        entries, algo = source.check()
        build.git_tree.export_tree(source.root, export, entries, algo)
        build.reject_config(export, env)
        recipe = build.recipe_for(source, source, env)
        recipe["command"] = [
            "cargo",
            "build",
            "--offline",
            "--locked",
            "--package",
            "emuella-jpip-http",
            "--example",
            "qualify",
            "--target",
            recipe["target"],
        ]
        subprocess.run(
            [*recipe["command"], "--target-dir", target], cwd=export, env=env, check=True
        )
        build.git_tree.check_files(export, entries, algo, exact=True)
        program = target / recipe["target"] / "debug/examples/qualify"
        sha = build.digest(program)
        probe.record(example_recipe=recipe, sha256=sha)
        yield program
        require(build.digest(program) == sha, "changed explicit-window client")
        source.check()


def sandbox(probe, program):
    return [
        WRAPPER,
        "--unshare-net",
        "--unshare-pid",
        "--unshare-user",
        "--uid",
        "0",
        "--gid",
        "0",
        "--cap-add",
        "CAP_NET_BIND_SERVICE",
        "--die-with-parent",
        "--clearenv",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "PATH",
        "/usr/bin",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/bin",
        "/bin",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib",
        "/lib64",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--chdir",
        "/tmp",
        "--ro-bind",
        probe.codec,
        "/codec",
        "--ro-bind",
        program,
        "/qualify",
        "--ro-bind",
        Path(__file__).resolve().parent,
        "/scripts",
    ]


def qualify(output, peers):
    tools = dict(
        java=JAVA,
        bwrap=WRAPPER,
        openjpeg=Path("/usr/bin/opj_decompress"),
        python=Path("/usr/bin/python3").resolve(),
    )
    pins = dict(java="8f9be20e940d4e4fec9497a9179b80bbf3e7f1704df7ea77500b0968c024eaca")
    files = {peers.resolve() / name: sha for name, sha in JARS.items()}
    lib = JAVA.parent.parent / "lib"
    files[lib / "server/libjvm.so"] = (
        "43309cd90454678e0af31935f35151e1fc1956244ec873897fe8bf170becf291"
    )
    files[lib / "modules"] = "6adc428946d05607a84be2425db80e1fc90ec437d9ab862f6e7d1734155b2b69"
    with Probe(output, tools, pins=pins) as probe, example(probe) as program:
        require(
            all(layer2.build.digest(path) == pinsum for path, pinsum in files.items()),
            "unexpected Java runtime or CADI archive",
        )
        probe.record(
            peer="CADI 3.1",
            runtime="OpenJDK 27",
            source_sha256=digest(SOURCE),
            inputs={str(k): v for k, v in files.items()},
        )
        cmd = sandbox(probe, program)
        cmd += ["--ro-bind", "/etc/java-openjdk", "/etc/java-openjdk"]
        for name in JARS:
            cmd += ["--ro-bind", peers.resolve() / name, "/" + name]
        cmd += ["/usr/bin/python3", "-B", "/scripts/qualify_jpip.py", "--isolated"]
        result = probe.run(cmd, probe.root, timeout=60)
        require(
            all(layer2.build.digest(path) == pinsum for path, pinsum in files.items()),
            "Java runtime or CADI archive changed",
        )
        for line in result.stdout.splitlines():
            probe.record(**json.loads(line))
        require(
            result.returncode == 0 and len(result.stdout.splitlines()) == 14,
            "incomplete isolated probe",
        )


if __name__ == "__main__":
    if sys.argv[1:] == ["--isolated"]:
        isolated()
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("output", type=Path)
        parser.add_argument("peers", type=Path)
        args = parser.parse_args()
        qualify(args.output, args.peers)
