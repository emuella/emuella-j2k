#!/usr/bin/env python3
"""Offline controls for the authored JPX sample maps and comparisons."""

from dataclasses import replace
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock

sys.dont_write_bytecode = True

import qualify_jpx as jpx  # noqa: E402


CASES = {case.name: case for case in jpx.cases()}


class Pictures(unittest.TestCase):
    def test_every_first_picture_rejects_fallback_and_wrong_layer(self):
        for case in CASES.values():
            with self.subTest(case=case.name):
                self.assertEqual(jpx.classify(case, jpx.BACKGROUND), "fallback RGB only")
                first = case.frames[0][:3]
                self.assertEqual(jpx.classify(case, first), "first picture RGB match")
                wrong = jpx.over(jpx.BACKGROUND, jpx.OTHER, (8, 4))[:3]
                self.assertEqual(jpx.classify(case, wrong), "different RGB")
                with self.assertRaises(jpx.ProbeError):
                    jpx.classify(replace(case, frames=(jpx.BACKGROUND,)), first)

    def test_local_coordinates(self):
        for name, right, bottom, sx, sy in [
            ("offset", 23, 11, 15, 7),
            ("clip", 31, 23, 6, 4),
            ("crop", 16, 8, 10, 5),
            ("turn", 15, 19, 15, 0),
            ("crop-turn-flip", 12, 12, 10, 5),
            ("scale", 31, 19, 15, 7),
            ("scale", 9, 4, 0, 0),
        ]:
            with self.subTest(case=name):
                plane = CASES[name].frames[0][0]
                self.assertEqual(plane[bottom * 32 + right], jpx.FOREGROUND[0][sy * 16 + sx])

    def test_alpha_and_reused_stream(self):
        binary = CASES["binary"]
        self.assertEqual(binary.registration[1], (2, 1))
        self.assertEqual(binary.frames[0][0][136:138], bytes([jpx.BACKGROUND[0][136], 132]))
        straight = CASES["straight"]
        self.assertNotEqual(straight.frames, CASES["premultiplied"].frames)
        self.assertNotEqual(straight.frames, CASES["offset"].frames)
        timed = CASES["timed"]
        self.assertEqual([step["life"] for step in timed.instructions], [0, 120, 70, 150])
        first, second, third = timed.frames
        self.assertEqual(len(set(timed.frames)), 3)
        self.assertFalse(jpx.measurement(first, second)["exact"])
        self.assertFalse(jpx.measurement(first, third)["exact"])
        self.assertEqual(third[0][8 * 32 + 7], first[0][8 * 32 + 7])
        self.assertNotEqual(third[0][8 * 32 + 7], second[0][8 * 32 + 7])
        self.assertEqual(third[0][14 * 32 + 11], jpx.FOREGROUND[0][0])

    def test_wrong_tick_persistence_and_order(self):
        timed = CASES["timed"]
        group = dict(repeats=0, reserved=None, tick=1, instructions=timed.instructions)
        comp = dict(width=32, height=24, repeats=2, instruction_sets=[group])
        jpx.check_composition(timed, comp)
        a, b, c, d = timed.instructions
        for change in (
            dict(tick=2),
            dict(instructions=[a, c, b, d]),
            dict(instructions=[a, b, dict(c, persist=True), d]),
        ):
            comp["instruction_sets"] = [dict(group, **change)]
            with self.assertRaises(jpx.ProbeError):
                jpx.check_composition(timed, comp)

    def test_peer_failure_is_inconclusive(self):
        probe = Mock()
        probe.run.return_value.returncode = 1
        jpx.openjpeg(probe, Path("absent"), "unknown", CASES["offset"], Path("."))
        self.assertEqual(probe.record.call_args.kwargs["result"], "inconclusive")


class PlaneFiles(unittest.TestCase):
    def test_headers_extents_channels_and_frames(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        first, second = root / "x_0_0.pgx", root / "x_1_0.pgx"
        good = b"PG ML +8 2 1\n\x00\xff"
        first.write_bytes(good)
        with self.assertRaises(jpx.ProbeError):
            jpx.pgx(root, "x", (2, 1), 1, 2)
        second.write_bytes(good)
        self.assertEqual(jpx.pgx(root, "x", (2, 1), 1, 2), [(b"\x00\xff",)] * 2)
        for bad in (
            good[:-1],
            good + b"x",
            good.replace(b"+", b"-"),
            good.replace(b"8", b"7"),
            good.replace(b"2 1", b"1 2"),
        ):
            first.write_bytes(bad)
            with self.subTest(bad=bad), self.assertRaises(jpx.ProbeError):
                jpx.pgx(root, "x", (2, 1), 1, 2)
        first.write_bytes(good)
        (root / "x_0_1.pgx").write_bytes(good)
        with self.assertRaises(jpx.ProbeError):
            jpx.pgx(root, "x", (2, 1), 1, 2)


if __name__ == "__main__":
    unittest.main()
