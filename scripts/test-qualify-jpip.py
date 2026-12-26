#!/usr/bin/env python3
"""Test the optional observer with authored bytes and no listeners or peer tools."""

from copy import deepcopy
import unittest
from unittest.mock import patch

import qualify_jpip as jp


def request(query):
    return (
        f"GET /grey.jpc?{query} HTTP/1.1\r\nHost: 127.0.0.1:31001\r\n"
        "Accept: image/jpp-stream\r\n\r\n"
    ).encode()


def response(body, fields=b""):
    return (
        b"HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\n"
        + fields
        + b"Transfer-Encoding: chunked\r\n\r\n"
        + f"{len(body):x}\r\n".encode()
        + body
        + b"\r\n0\r\n\r\n"
    )


class WireTests(unittest.TestCase):
    def test_cache_continuation_and_wire_accounting(self):
        requests = (
            request("tid=0&cnew=http&fsiz=3,2&len=7&type=jpp-stream")
            + request("tid=abc&cid=c&fsiz=3,2&len=7&type=jpp-stream")
            + request("cid=c&cclose=*&len=0")
        )
        first = response(
            b"\x40\x06\x00\x03abc\x00\x04\x00",
            b"JPIP-tid: abc\r\nJPIP-cnew: cid=c,transport=http\r\n",
        )
        last = response(b"\x50\x06\x03\x02de\x00\x02\x00")
        replies = first + last + b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
        rows, cache = jp.observe(requests, replies)
        self.assertEqual(cache.bins, {(6, 0): b"abcde"})
        self.assertEqual(cache.complete, {(6, 0)})
        self.assertEqual(rows[1]["added"], 2)
        self.assertEqual(sum(r["wire_bytes"] for r in rows), len(replies))
        self.assertEqual(sum(r["request_bytes"] for r in rows), len(requests))
        counts = f"1 {len(first)} 3 4\n2 {len(first) + len(last)} 5 2\n".encode()
        windows = ["fsiz=3,2&len=7"]
        jp.counters(counts, rows, windows)
        for change in (
            counts.replace(b"5 2", b"6 2"),
            counts.replace(b"3 4", b"3 2"),
            counts.replace(str(len(first)).encode(), b"7"),
        ):
            with self.assertRaises(jp.ProbeError):
                jp.counters(change, rows, windows)
        for key, value in (("fsiz", "3,1"), ("layers", "2")):
            changed = deepcopy(rows)
            changed[1]["served"][key] = value
            with self.assertRaises(jp.ProbeError):
                jp.counters(counts, changed, windows)
        with self.assertRaises(jp.ProbeError):
            jp.counters(counts, rows, ["fsiz=1,1&len=7"])
        for change in (
            requests.replace(b"cid=c", b"cid=b"),
            requests.replace(b"tid=abc", b"tid=abx"),
            requests.replace(b"grey.jpc", b"other.jp2"),
            requests.replace(b"cclose=*", b"cclose=other"),
        ):
            with self.assertRaises(jp.ProbeError):
                jp.observe(change, replies)

    def test_complete_response_and_chunk_boundaries(self):
        query = request("tid=0&type=jpp-stream")
        reply = response(b"\x50\x06\x00\x02xy\x00\x02\x00", b"JPIP-tid: abc\r\n")
        jp.observe(query, reply)
        for size in range(len(reply)):
            with self.subTest(size=size), self.assertRaises(jp.ProbeError):
                jp.observe(query, reply[:size])
        for change in (
            reply + b"x",
            reply.replace(b"9\r\n", b"8\r\n"),
            reply.replace(b"chunked", b"chunked\r\nContent-Length: 0"),
        ):
            with self.assertRaises(jp.ProbeError):
                jp.observe(query, change)
        changed = reply.replace(b"image/jpp-stream", b"image/jpt-stream")
        rows, cache = jp.observe(query, changed)
        self.assertIn("wrong_type", rows[0])
        self.assertFalse(cache.bins)

    def test_data_limits_ids_and_final_markers(self):
        # Extended precinct 17 followed by a dependent header.
        body = b"\xe1\x11\x01\x00\x00\x01\x00x\x31\x00\x01\x01y\x00\x02\x01Z"
        cache = jp.Cache()
        row = cache.absorb(body, "jpp", len(body) - 4)
        self.assertEqual(cache.bins, {(0, 145): b"x", (0, 1): b"y"})
        self.assertEqual(row["messages"][1], [1, 1, 0, 1, True, 1])
        self.assertEqual(row["eor"], 2)
        with self.assertRaises(jp.ProbeError):
            jp.Cache().absorb(body, "jpp", len(body) - 5)
        for wrong in (
            body[:-1],
            body + b"data",
            b"\x01",
            b"\xff" * 14,
            b"\x50\x04\x00\x00\x00\x02\x00",
            body.replace(b"\x31", b"\x21\x01"),
        ):
            with self.assertRaises(jp.ProbeError):
                jp.Cache().absorb(wrong, "jpp", 99)
        with self.assertRaises(jp.ProbeError):
            cache.absorb(b"\x31\x01\x01z\x00\x02\x00", "jpp", 99)

    def test_precinct_inventory_rejects_ignored_layer_and_resolution(self):
        target = bytes(range(110))
        packets = [bytes([x]) for x in range(6)]
        bins = {(8, 0): b"", (6, 0): target[:68], (2, 0): b"", (0, 0): b"\x00"}
        cache = jp.Cache(bins, {(8, 0), (6, 0), (2, 0)})
        jp.exact_bins(cache, target, packets, layers=1, reduce=True)
        for requested in (dict(layers=1), dict(reduce=True), dict()):
            with self.assertRaises(jp.ProbeError):
                jp.exact_bins(cache, target, packets, **requested)
        for change in ({(0, 0): b"\x01"}, {(2, 0): target[70:80]}):
            with self.assertRaises(jp.ProbeError):
                jp.exact_bins(
                    jp.Cache(bins | change, cache.complete), target, packets, layers=1, reduce=True
                )

    def test_wrong_sample_geometry_and_extent(self):
        data = jp.crop(5, 9, 19, 13)
        self.assertEqual(len(data), 247)
        self.assertEqual(jp.measure(data, data)["status"], "exact")
        self.assertEqual(jp.measure(data, jp.crop(0, 0, 19, 13))["status"], "different")
        self.assertEqual(jp.measure(data, data[:-1])["status"], "wrong extent")
        self.assertEqual(jp.measure(data, bytes(528))["status"], "wrong extent")
        for wrong in (
            b"P5\n13 19\n255\n" + data,
            b"P5\n19 13\n127\n" + data,
            b"P5\n19 13\n255\n" + data + b"x",
        ):
            with self.assertRaises(jp.ProbeError):
                jp.frame(wrong, 19, 13)

    def test_never_execute_controller_on_an_unisolated_host(self):
        with patch.object(jp.socket, "if_nameindex", return_value=[(1, "lo"), (2, "eth0")]):
            with self.assertRaises(jp.ProbeError):
                jp.isolated()


if __name__ == "__main__":
    unittest.main()
