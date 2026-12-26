"""Check Part 2 comparators and controls without invoking a codec."""

from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import qualify_part2 as q


class Part2Tests(unittest.TestCase):
    def setUp(self):
        self.cases = {case.name: case for case in q.cases()}
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def test_signed_endpoints_and_pfm_byte_order(self):
        for bits in (8, 16):
            case = self.cases[f"ht-sign-{bits}"]
            low = -(1 << (bits-1))
            self.assertEqual(q.mapped((low, -1, 0, 1), bits), (-1, low, 0, 1))
            data = q.pfm(case)
            words = data.split(b"\n", 3)[3]
            self.assertEqual(struct.unpack_from("<i", words)[0],
                             case.planes[0][-q.W] << (32-bits))
            self.assertEqual(q.read_pfm(data, case), case.planes)
            for invalid in (data[:-1], data+b"0", data[:-4]+b"\1\0\0\0",
                            data.replace(b"-1.0", b"1.0")):
                with self.assertRaises(q.ObservationError):
                    q.read_pfm(invalid, case)

    def test_exact_pgx_domain(self):
        case = self.cases["ht-sign-16"]
        file = self.folder / "out.pgx"
        data = q.pgx(case, case.planes[0])
        file.write_bytes(data)
        self.assertEqual(q.pgx_set(self.folder, "out", case), case.planes)
        for invalid in (data[:-1], data+b"0", data.replace(b"-16", b"+16"),
                        data.replace(b"-16", b"-15"), data.replace(b"19 13", b"13 19")):
            file.write_bytes(invalid)
            with self.assertRaises(q.ObservationError):
                q.pgx_set(self.folder, "out", case)
        file.write_bytes(data)
        (self.folder / "out_1.pgx").write_bytes(data)
        with self.assertRaises(q.ObservationError):
            q.pgx_set(self.folder, "out", case)

    def test_no_plane_substitution_or_ignored_stage(self):
        case = self.cases["ht-wavelet"]
        self.assertEqual(q.disposition(case, case.planes, case.planes)["result"], "matches-control")
        wrong = case.expected[::-1]
        self.assertEqual(q.disposition(case, wrong, case.planes)["result"], "discrepancy")
        self.assertEqual(q.disposition(case, case.expected, case.planes)["result"], "exact")
        with self.assertRaises(q.ObservationError):
            q.metrics(case.expected, case.expected[:2])
        mask = self.cases["classic-mask"]
        self.assertEqual(q.disposition(mask, mask.expected, mask.planes)["result"], "measured")

    def test_pnm_projection_and_extent(self):
        case = self.cases["ht-dfs"]
        data = b"P6\n19 13\n255\n" + bytes(x for pixel in zip(*case.planes) for x in pixel)
        self.assertEqual(q.read_pnm(data, case), case.planes)
        for invalid in (data[:-1], data+b"0", data.replace(b"255", b"127")):
            with self.assertRaises(q.ObservationError):
                q.read_pnm(invalid, case)

    def test_missing_or_inactive_nlt_even_with_marker_bytes_in_packet(self):
        case = self.cases["ht-sign-8"]
        siz = struct.pack(">H8IH", 0xC200, q.W, q.H, 0, 0, q.W, q.H, 0, 0, 1)
        header = [(q.SIZ, siz + bytes([135, 1, 1])), (q.CAP, b"\0\2\0\0\0\4"),
                  (q.COD, bytes([0, 0, 0, 1, 0, 1, 4, 4, 64, 1])),
                  (q.QCD, bytes([96, 64, 72, 72, 80]))]
        nlt = (q.NLT, bytes([255, 255, 135, 3]))
        tail = b"\xff\x93\xff\x76\0\6\xff\xff\x87\3\xff\xd9"

        def stream(*extensions):
            return q.assemble([*header, *extensions, (q.SOT, bytes(8))], tail)

        self.assertEqual(q.signals(case, stream(nlt))["nlt_type"], 3)
        for data in (stream(), stream(nlt, nlt), stream((q.NLT, bytes([255, 255, 135, 0]))),
                     stream((q.NLT, bytes([255, 255, 7, 3]))), stream(nlt)[:-1]):
            with self.assertRaises(q.ObservationError):
                q.signals(case, data)

    def test_widen_only_the_selected_dfs(self):
        case = self.cases["ht-dfs-wide"]
        tail = b"\xff\x93\xff\x72\0\5\1\1\x80\xff\xd9"
        original = [(q.DFS, b"\1\1\x80"), (q.SOT, bytes(8))]
        parts, packets = q.headers(q.authored(case, q.assemble(original, tail)))
        self.assertEqual(parts[0], (q.DFS, b"\0\1\1\x80"))
        self.assertEqual(packets, tail)
        with self.assertRaises(q.ObservationError):
            q.authored(case, q.assemble(parts, tail))

    def test_plain_quantiser_control_withdraws_part2_and_keeps_packets(self):
        tail = b"\xff\x93\0\xff\xd9"
        for name in ("classic", "ht"):
            ht = name == "ht"
            rsiz = 0x4000 if ht else 0
            guard = 0x60 if ht else 0x40
            for feature, flag, style, adjustment in (
                ("deadzone", 2, 4, b"\x40\0"), ("trellis", 4, 10, b""),
            ):
                with self.subTest(coder=name, feature=feature):
                    case = self.cases[f"{name}-{feature}"]
                    siz = struct.pack(">H8IH", rsiz | 0x8000 | flag, q.W, q.H,
                                      0, 0, q.W, q.H, 0, 0, 1) + b"\7\1\1"
                    cap = [(q.CAP, b"\0\2\0\0\0\x20")] if ht else []
                    step = b"\x28\0"
                    qcd = bytes([guard | style]) + adjustment + step
                    data = q.assemble([(q.SIZ, siz), *cap, (q.QCD, qcd)], tail)
                    plain = q.control(case, data, self.folder)
                    self.assertEqual(q.headers(plain), ([
                        (q.SIZ, rsiz.to_bytes(2) + siz[2:]), *cap,
                        (q.QCD, bytes([guard | 2]) + step),
                    ], tail))

    def test_plain_quantiser_control_requires_decoded_samples(self):
        case = self.cases["ht-trellis"]
        with patch.object(q, "signals", return_value={}), \
             patch.object(q, "control", return_value=b"plain"), \
             patch.object(q, "ours", side_effect=[case.planes, None]):
            with self.assertRaisesRegex(q.ObservationError, "quantisation control"):
                q.check_case(None, self.folder, case, b"extended")

    def test_peer_controls_and_exceptions(self):
        case = self.cases["ht-sign-8"]
        other = (q.mapped(case.planes[0], 8),)
        with patch.object(q, "reader", side_effect=[case.planes, case.planes]):
            result = q.try_reader(None, None, "ojph_expand", self.folder, case, other)
            self.assertEqual(result["result"], "inconclusive")
        with patch.object(q, "reader", side_effect=[case.planes, other]):
            result = q.try_reader(None, None, "ojph_expand", self.folder, case, other)
            self.assertEqual(result["result"], "exact")
        with patch.object(q, "reader", side_effect=subprocess.TimeoutExpired("peer", 1)):
            result = q.attempt(q.reader)
            self.assertEqual(result["reason"], "timeout")
        with patch.object(q, "reader", side_effect=q.ProbeError("identity changed")):
            with self.assertRaises(q.ProbeError):
                q.attempt(q.reader)


if __name__ == "__main__":
    unittest.main()
