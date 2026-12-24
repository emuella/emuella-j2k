#!/usr/bin/env python3
"""Tests of the interoperability report, with stand-ins for the readers."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True

SPEC = importlib.util.spec_from_file_location(
    "interoperability", Path(__file__).with_name("run-interoperability.py")
)
report = importlib.util.module_from_spec(SPEC)
sys.modules["interoperability"] = report
SPEC.loader.exec_module(report)

GREY = (report.plane(0, 8),)
SIGNED = (report.plane(0, 12, signed=True),)


class ReportTests(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.place = Path(temporary.name)

    def outcome(self, code: str, case=None, seconds: float = 30) -> str:
        case = case or report.Case("grey", "grey.j2k", GREY)
        source = self.place / "in.pgm"
        source.write_bytes(report.pnm(GREY))
        stand_in = report.Reader(
            "Stand-in", "", lambda *_: ["-c", f"import shutil, sys, time\n{code}", str(source)],
            lambda _, folder: report.read_pnm(folder / "out.pgm"))
        folder = Path(tempfile.mkdtemp(dir=self.place)) / "reader"
        return report.outcome(sys.executable, stand_in, case, source, folder, seconds)

    def test_each_outcome_has_its_words(self) -> None:
        copy = "shutil.copy(sys.argv[1], 'out.pgm')"
        change = ("data = bytearray(open(sys.argv[1], 'rb').read()); data[-1] ^= 4;"
                  "open('out.pgm', 'wb').write(data)")
        for code, expected in (
            (copy, "same samples"),
            (change, "DIFFERS by 4"),
            ("print('a diagnostic'); sys.exit(1)", "refused"),
            ("pass", "no output"),
            ("open('out.pgm', 'w').write('unlike')", "other output"),
            ("open('out.pgm', 'wb').write(b'P5 1 1 255\\n0')", "other size"),
        ):
            with self.subTest(expected=expected):
                self.assertEqual(self.outcome(code), expected)
        self.assertEqual(self.outcome("time.sleep(60)", seconds=0.5), "timed out")
        lossy = report.Case("grey", "grey.j2k", GREY, lossy=True)
        self.assertEqual(self.outcome(change, lossy), "within 4")

    @unittest.skipIf(sys.platform == "win32", "Windows has no signals")
    def test_a_reader_that_is_killed_crashed(self) -> None:
        self.assertEqual(self.outcome("import os; os.kill(os.getpid(), 9)"), "crashed")

    def test_what_a_reader_cannot_give_is_not_tried(self) -> None:
        movie = next(case for case in report.cases() if case.layout == "movie")
        signed = next(case for case in report.cases() if case.planes[0].signed)
        place = self.place
        self.assertIsNone(report.openjpeg(movie, place, place))
        self.assertIsNone(report.openjph(signed, place, place))
        self.assertIsNone(report.ffmpeg(signed, place, place))
        reader = report.READERS[0]
        self.assertEqual(report.outcome("absent", reader, movie, place, place, 1), "not tried")

    def test_pictures_come_back_from_their_files(self) -> None:
        path = self.place / "picture"
        for planes in (GREY, report.colours(), report.colours(16)):
            path.write_bytes(report.pnm(planes))
            self.assertEqual(tuple(report.read_pnm(path)), planes)
        for planes in (GREY, SIGNED, (report.plane(1, 16),)):
            path.write_bytes(report.pgx(planes[0]))
            self.assertEqual(report.read_pgx(path), planes[0])
        for data in (b"P6 2 2 255\n0", b"PG ML + 8 2 2\n0", b"P7", b""):
            path.write_bytes(data)
            for read in (report.read_pnm, report.read_pgx):
                self.assertRaises(ValueError, read, path)

    def test_samples_without_a_header_follow_the_case(self) -> None:
        path = self.place / "raw"
        for case in report.cases():
            if case.planes[0].signed:
                continue
            order = "big"
            size = (case.planes[0].bits + 7) // 8
            step = 3 if case.layout in ("420", "movie", "rgb") else 1
            samples = []
            for at in range(0, len(case.planes), step):
                group = [each.samples for each in case.planes[at : at + step]]
                samples += (sum(group, ()) if case.layout in ("grey", "420")
                            else [value for pixel in zip(*group, strict=True) for value in pixel])
            path.write_bytes(b"".join(value.to_bytes(size, order) for value in samples))
            self.assertEqual(tuple(report.read_raw(case, path, order)), case.planes, case.name)
            path.write_bytes(path.read_bytes() + bytes(size))
            self.assertRaises(ValueError, report.read_raw, case, path, order)

    def test_files_have_names_of_their_own(self) -> None:
        names = [case.output for case in report.cases()]
        self.assertEqual(len(names), len(set(names)))


if __name__ == "__main__":
    unittest.main()
