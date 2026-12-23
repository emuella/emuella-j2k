#!/usr/bin/env python3
"""Tests of the choice of licence texts in binary dependency notices."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path, PurePosixPath

SPEC = importlib.util.spec_from_file_location(
    "notices", Path(__file__).with_name("generate-binary-dependency-notices.py")
)
notices = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(notices)

FILES = [PurePosixPath(f"LICENSE-{name}") for name in ("0BSD", "APACHE", "MIT")]


class SplitNoticesTests(unittest.TestCase):
    def test_an_alternative_not_taken_is_left_out(self) -> None:
        self.assertEqual(
            notices.split_notices(FILES, "0BSD OR MIT OR Apache-2.0"),
            (FILES[1:], FILES[:1]),
        )

    def test_every_text_is_kept_when_the_licence_may_apply(self) -> None:
        for spdx in (
            "0BSD",
            "MIT OR Apache-2.0",
            "0BSD AND (MIT OR Apache-2.0)",
            "0BSD OR MIT AND Apache-2.0",
            "(0BSD OR MIT OR Apache-2.0) AND Zlib",
        ):
            with self.subTest(spdx=spdx):
                self.assertEqual(notices.split_notices(FILES, spdx), (FILES, []))

    def test_every_text_is_kept_without_the_texts_that_are_taken(self) -> None:
        spdx = "0BSD OR MIT OR Apache-2.0"
        for files in (FILES[:1], FILES[:2], [FILES[0], FILES[2]]):
            with self.subTest(files=files):
                self.assertEqual(notices.split_notices(files, spdx), (files, []))

    def test_other_and_nested_texts_are_kept(self) -> None:
        files = [*FILES[1:], PurePosixPath("NOTICE"), PurePosixPath("src/LICENSE-0BSD")]
        spdx = "0BSD OR MIT OR Apache-2.0"
        self.assertEqual(notices.split_notices(files, spdx), (files, []))


if __name__ == "__main__":
    unittest.main()
