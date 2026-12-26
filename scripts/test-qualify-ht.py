#!/usr/bin/env python3
"""Offline controls for the optional HT comparisons."""

import struct
import sys
import unittest

sys.dont_write_bytecode = True

import qualify_ht as ht  # noqa: E402


def seed():
    def segment(code, payload):
        return struct.pack(">BBH", 255, code, 2+len(payload)) + payload

    siz = struct.pack(">H8IH", 0x4000, 4, 4, 0, 0, 4, 4, 0, 0, 1) + bytes([7, 1, 1])
    # Decoy QCD in a comment. No entropy decoder consumes this synthetic input.
    return (b"\xff\x4f" + segment(0x51, siz) + segment(0x50, bytes([0, 2, 0, 0, 0, 1]))
            + segment(0x52, bytes([0, 0, 0, 1, 0, 1, 4, 4, 64, 1]))
            + segment(0x64, b"\0\0\xff\x5c\0\4\0\x40")
            + segment(0x5C, bytes([0, 64, 72, 72, 80]))
            + segment(0x90, struct.pack(">HIBB", 0, 15, 0, 1)) + b"\xff\x93\0\xff\xd9")


class ProbeTests(unittest.TestCase):
    def test_guard_split_keeps_capacity_and_packets(self):
        original = seed()
        segments, start, body = ht.header(original)
        for n in (1, 2):
            data = ht.split_guard(original, n)
            other, _, payload = ht.header(data)
            self.assertEqual(body, payload)
            self.assertEqual(original[:start], data[:start])
            self.assertEqual(original[start+5:], data[start+5:])
            self.assertEqual(segments[0x50], other[0x50])
            q = other[0x5C]
            self.assertEqual(q[0] >> 5, n)
            self.assertEqual([(v >> 3)+n-1 for v in q[1:]], [7, 8, 8, 9])
        for n in (-1, 8):
            self.assertRaises(ht.ProbeError, ht.split_guard, original, n)

    def test_reject_ignored_feature_or_wrong_extent(self):
        data = seed()
        ht.inspect(data, (4, 4), [8], 64, 1)
        for change in (dict(order=3), dict(precincts=b"33"), dict(layers=2), dict(shift=9)):
            self.assertRaises(ht.ProbeError, ht.inspect, data, (4, 4), [8], 64, 1, **change)
        for bad in (data[:-1], data+b"\0", data[:-3]+data[-2:]):
            self.assertRaises(ht.ProbeError, ht.header, bad)

    def test_mixed_requires_two_distinct_packet_choices(self):
        mixed, left, right = [b"a", b"d"], [b"a", b"b"], [b"c", b"d"]
        self.assertEqual(ht.mixed_kinds(mixed, left, right), ["ht", "classic"])
        for bad in (left, right, [b"a", b"?"]):
            self.assertRaises(ht.ProbeError, ht.mixed_kinds, bad, left, right)
        self.assertRaises(ht.ProbeError, ht.mixed_kinds, mixed, mixed, right)

    def test_layers_require_real_second_contribution(self):
        raw = b"\xff\x91\0\4\0\0\xc8\xff\x92a\xff\x91\0\4\0\1\xe0\xff\x92b"
        parts = ht.packets(raw)
        ht.layer_control(parts, False)
        self.assertRaises(ht.ProbeError, ht.layer_control, parts, True)
        parts[1][0] = b"\xf0"
        ht.layer_control(parts, True)
        self.assertRaises(ht.ProbeError, ht.layer_control, parts, False)
        self.assertRaises(ht.ProbeError, ht.layer_control, ht.packets(raw[:-1]), False)
        self.assertRaises(ht.ProbeError, ht.packets, raw.replace(b"\xff\x92", b""))

    def test_native_sign_and_precision_are_checked_before_comparison(self):
        data = b"PG ML -12 2 1\n\xf8\0\7\xff"
        self.assertEqual(ht.pixels(data, (2, 1), -12), [-2048, 2047])
        for bad in (data[:-1], data+b"\0", data.replace(b"-", b"+"), data.replace(b"12", b"13"),
                    data.replace(b"2 1", b"1 2"), data[:-2]+b"\x08\0"):
            self.assertRaises(ht.ProbeError, ht.pixels, bad, (2, 1), -12)
        self.assertRaises(ht.ProbeError, ht.pixels, b"P5\n2 1\n254\nxx", (2, 1))

    def test_layout_comparison_uses_overlapping_samples_only(self):
        values = [0x0102, 0x0304, 0x0506, 0x0708]
        counts = ht.alignment(values, struct.pack("<4H", *values), 2)
        self.assertEqual(counts["little"][0], [0, 4])
        self.assertEqual(counts["big"][0], [4, 4])
        for offset in (-1, 1, -2, 2):
            self.assertEqual(counts["little"][offset], [3, 3])
        self.assertEqual(counts["little"][4], [2, 2])


if __name__ == "__main__":
    unittest.main()
