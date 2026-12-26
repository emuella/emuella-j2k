"""Offline controls for the optional native and presentation comparisons."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True

import qualify_presentation as probe  # noqa: E402
from interop_probe import ProbeError  # noqa: E402


class NativeTests(unittest.TestCase):
    def test_sign_precision_extent_and_plane_count(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        depths = (20, -18)
        planes = [probe.values(i, depth) for i, depth in enumerate(depths)]
        names = probe.write_planes(root, depths, planes)
        for i, name in enumerate(names):
            (root / name).rename(root / f"out_{i}.pgx")
        self.assertEqual(probe.read_planes(root, "out", depths), planes)
        for wrong in ((20,), (20, -18, 8), (20, 18), (19, -18), (-18, 20)):
            with self.subTest(wrong=wrong), self.assertRaises(ProbeError):
                probe.read_planes(root, "out", wrong)
        path = root / "out_1.pgx"
        data = path.read_bytes()
        for bad in (data[:-1], data + b"\0", data.replace(b"7 3", b"3 7"),
                    data.replace(b"ML", b"LM")):
            path.write_bytes(bad)
            with self.assertRaises(ProbeError):
                probe.read_planes(root, "out", depths)

    def test_missing_duplicate_and_truncated_box(self):
        box = b"\0\0\0\x09colr\x02"
        self.assertEqual(probe.box(box, b"colr"), b"\x02")
        for bad in (box[:-1], box + box, box.replace(b"colr", b"free")):
            with self.assertRaises(ProbeError):
                probe.box(bad, b"colr")


class ColourTests(unittest.TestCase):
    def test_profile_boundary_changes_only_class(self):
        profile = probe.profile(2, b"scnr", b"YCbr")
        self.assertEqual(profile[12:20], b"scnrYCbr")
        self.assertEqual(profile[:12] + b"mntr" + profile[16:], probe.profile(2, b"mntr", b"YCbr"))
        self.assertEqual(int.from_bytes(profile[:4], "big"), len(profile))

    def test_device_units_and_rounding(self):
        planes = [[255] * (probe.W * probe.H) for _ in range(3)]
        for space, full in ((b"3CLR", 100), (b"YCbr", 1), (b"RGB ", 255)):
            table = probe.cgats(space, planes)
            self.assertEqual(table.splitlines()[7].split(), ["0"] + [f"{full}.0"] * 3)
        clipped = probe.read_colours(table.replace("255.0 255.0 255.0", "-2.0 127.5 256.3"))
        self.assertEqual([band[0] for band in clipped], [0, 128, 255])

    def test_sample_alignment_and_complete_output(self):
        table = probe.cgats(b"RGB ", [[128] * (probe.W * probe.H)] * 3)
        for bad in (table.replace("RGB_R", "RGB_B"), table.replace("\n1 ", "\n2 "),
                    table.replace("128.0", "nan"), table.replace("128.0", "128.0 1"),
                    table.replace("END_DATA\n", ""), table + "0 0 0 0\n"):
            with self.subTest(bad=bad), self.assertRaises(ProbeError):
                probe.read_colours(bad)

    def test_no_arithmetic_pass_or_credit_for_ignored_profiles(self):
        device = [[128] * 2] * 3
        colour = [[130] * 2, [150] * 2, [180] * 2]
        self.assertEqual(probe.colour_result(device, device, False), "unchanged device samples")
        self.assertEqual(probe.colour_result(device, colour, True), "measurement")
        colour[2][1] += 1
        self.assertIn("non-uniform", probe.colour_result(device, colour, True))


if __name__ == "__main__":
    unittest.main()
