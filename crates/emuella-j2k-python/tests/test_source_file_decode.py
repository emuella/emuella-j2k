"""The Python binding's `SourceFileDecoder` against the facade's, and its reads.

The manifest that `test_general_decode.py` describes has, as `source`, the
answers of the facade's `SourceFileDecoder` to each request of a JP2 or JPH
file. `test_source_decode.py` tests what every source may do wrong.
"""

import io
import os
import struct
import unittest

import numpy

import emuella_j2k
import test_general_decode as general
import test_source_decode as source


def tiled(**options):
    """A file whose codestream has sixteen tiles."""
    options = emuella_j2k.FileOptions("grayscale", **options)
    return emuella_j2k.wrap_codestream(source.tiled(), options)


class FacadeParity(source.FacadeParity):
    """A path and a file object answer as the facade's `SourceFileDecoder` does."""

    opener = emuella_j2k.SourceFileDecoder

    @staticmethod
    def opens(fixture):
        return fixture["info"]["container"] is not None

    @staticmethod
    def arguments(request):
        return general.request_kwargs(request)

    def test_every_kind_of_request_is_compared(self):
        answered = {
            (kwargs["mode"], "region" in kwargs, "any_icc_profile" in kwargs)
            for _, _, kwargs, answers in self.cases
            if "error" not in answers["decode"]
        }
        self.assertGreaterEqual(
            answered,
            {
                ("components", False, False),
                ("components", True, False),
                ("rendered", False, False),
                ("rendered", True, False),
                ("rendered", False, True),
                ("rendered", True, True),
            },
        )
        formats = {fixture["info"]["format"] for fixture, *_ in self.cases}
        self.assertEqual(formats, {"jp2", "jph"})

    def test_off_grid_sycc_crops(self):
        fixture = next(f for f in self.manifest["fixtures"] if f["name"] == "container-sycc")
        data = (self.root / fixture["file"]).read_bytes()
        file = source.File(data)
        for decoder in (emuella_j2k.Decoder(data), self.opener(file)):
            for reduce, width, height, y in ((0, 9, 4, 2), (1, 4, 2, 1)):
                with self.subTest(decoder=type(decoder).__name__, reduce=reduce):
                    options = {"region": (1, 2, 9, 4), "reduce": reduce}
                    file.reads.clear()
                    for request in ({}, options):
                        with self.assertRaises(emuella_j2k.ResourceLimitError):
                            decoder.describe_rendered(max_output_samples=1, **request)
                    decoder.describe_rendered()
                    plan = decoder.describe_rendered(**options)
                    self.assertEqual(file.reads, [])
                    self.assertEqual((plan["width"], plan["height"]), (width, height))
                    self.assertEqual(plan["color_model"], "rgb")
                    self.assertEqual(len(plan["components"]), 3)
                    for channel in plan["components"]:
                        self.assertEqual((channel["x_origin"], channel["y_origin"]), (1, y))
                        self.assertEqual((channel["precision"], channel["signed"]), (8, False))
                    image = decoder.decode(mode="rendered", **options)
                    self.assertEqual(plan["components"], image.components)
                    expected = next(
                        case["decode"] for case in fixture["cases"]
                        if case["request"]["mode"] == "rendered"
                        and case["request"]["region"] == list(options["region"])
                        and case["request"]["reduce"] == reduce
                    )
                    self.assertEqual(
                        [plane.tolist() for plane in image.planes],
                        general.expected_planes(self.root, expected),
                    )
                    if isinstance(decoder, self.opener):
                        self.assertTrue(file.reads)

    def test_opened_files(self):
        for fixture in filter(self.opens, self.manifest["fixtures"]):
            for kind, opened in self.sources(fixture):
                with self.subTest(fixture=fixture["name"], source=kind):
                    decoder = emuella_j2k.SourceFileDecoder(opened)
                    self.assertEqual(decoder.info, fixture["source"]["info"])
                    # The whole file in memory says the same, if less exactly
                    # why an ICC profile is not rendered.
                    self.assertEqual(
                        decoder.info | {"support_detail": None},
                        fixture["info"] | {"support_detail": None},
                    )
                    shape = fixture["source"]["rendered_shape"]
                    if "error" in shape:
                        self.assert_refusal(shape["error"], decoder.rendered_shape)
                    else:
                        self.assertEqual(decoder.rendered_shape(), shape)

    def test_rendered_shapes(self):
        shapes = [
            (fixture, general.icc_kwargs(case["request"]), case["rendered_shape"])
            for fixture in filter(self.opens, self.manifest["fixtures"])
            for case in fixture["cases"]
            if "rendered_shape" in case
        ]
        self.assertTrue(any("error" not in shape for _, _, shape in shapes))
        for fixture, kwargs, shape in shapes:
            decoder = emuella_j2k.SourceFileDecoder(self.root / fixture["file"])
            with self.subTest(fixture=fixture["name"], **kwargs):
                if "error" in shape:
                    self.assert_refusal(shape["error"], lambda: decoder.rendered_shape(**kwargs))
                else:
                    self.assertEqual(decoder.rendered_shape(**kwargs), shape)


class Reads(unittest.TestCase):
    """Opening and requests read what they need."""

    @classmethod
    def setUpClass(cls):
        cls.data = tiled(metadata=[("uuid", bytes(16), bytes(1 << 16))])

    def length(self, file):
        return sum(length for _, length in file.reads)

    def test_opening_passes_over_other_boxes(self):
        file = source.File(self.data)
        decoder = emuella_j2k.SourceFileDecoder(file)
        self.assertLess(self.length(file), 4096)
        file.reads.clear()
        self.assertEqual(decoder.info["container"]["codestream_count"], 1)
        decoder.rendered_shape()
        decoder.describe(tile=(1, 1))
        self.assertEqual(file.reads, [])

    def test_a_tile_reads_its_own_packets(self):
        file = source.File(self.data)
        decoder = emuella_j2k.SourceFileDecoder(file)
        samples = numpy.asarray(source.IMAGE)
        file.reads.clear()
        (plane,) = decoder.decode(tile=(3, 2)).planes
        side = source.TILE
        numpy.testing.assert_array_equal(
            plane, samples[2 * side : 3 * side, 3 * side : 4 * side]
        )
        self.assertLess(self.length(file), len(source.tiled()) // 8)
        self.assertGreater(decoder.retained_bytes, 0)
        decoder.release_retained()
        self.assertEqual(decoder.retained_bytes, 0)
        rendered = decoder.decode(mode="rendered")
        self.assertEqual(rendered.color_model, "grayscale")
        numpy.testing.assert_array_equal(rendered.planes[0], samples)


class Refusals(unittest.TestCase):
    """What a source or a request does wrong reaches the caller."""

    @classmethod
    def setUpClass(cls):
        cls.data = tiled()

    def test_a_read_that_raises(self):
        def fail():
            if armed:
                raise cause

        cause, armed = OSError("the disc is gone"), []
        decoder = emuella_j2k.SourceFileDecoder(source.File(self.data, fail))
        armed.append(True)
        for mode in ("components", "rendered"):
            with self.subTest(mode=mode):
                with self.assertRaisesRegex(emuella_j2k.SourceError, "the disc is gone") as raised:
                    decoder.decode(mode=mode)
                self.assertIs(raised.exception.__cause__, cause)
        with self.assertRaises(emuella_j2k.SourceError) as raised:
            emuella_j2k.SourceFileDecoder(source.File(self.data, fail))
        self.assertIs(raised.exception.__cause__, cause)

    def test_a_read_that_uses_the_decoder(self):
        decoder = None

        def decode():
            if decoder is not None:
                decoder.decode(mode="rendered")

        decoder = emuella_j2k.SourceFileDecoder(source.File(self.data, decode))
        with self.assertRaisesRegex(emuella_j2k.SourceError, "cannot use the decoder"):
            decoder.decode(max_threads=4)

    def test_cancellation(self):
        for mode in ("components", "rendered"):
            with self.subTest(mode=mode):
                flag = emuella_j2k.CancelFlag()
                file = source.File(self.data)
                decoder = emuella_j2k.SourceFileDecoder(file)
                # The first read of a request sets the flag that stops it.
                file.action = flag.cancel
                file.reads.clear()
                with self.assertRaises(emuella_j2k.CancelledError):
                    decoder.decode(mode=mode, cancel=flag, max_threads=1)
                self.assertLess(len(file.reads), 16)
                self.assertTrue(flag.cancelled)
                file.action = None
                retry = decoder.decode(mode=mode, cancel=emuella_j2k.CancelFlag())
                numpy.testing.assert_array_equal(retry.planes[0], numpy.asarray(source.IMAGE))

    def test_files_that_are_not_opened(self):
        open_file = emuella_j2k.SourceFileDecoder
        with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
            open_file(io.BytesIO(source.tiled()))
        self.assertEqual(raised.exception.feature, "input_format")
        for damaged in (b"", self.data[:20], self.data[:-9], self.data[:12] + bytes(64)):
            with self.subTest(length=len(damaged)):
                with self.assertRaises(emuella_j2k.InvalidInputError):
                    open_file(io.BytesIO(damaged))
        for limits, exception in (
            ({"max_boxes": 3}, emuella_j2k.ResourceLimitError),
            ({"max_bytes": 20}, emuella_j2k.ResourceLimitError),
            ({"max_header_bytes": 10}, emuella_j2k.UnsupportedError),
            ({"max_markers": 2}, emuella_j2k.UnsupportedError),
            ({"max_tile_parts": 15}, emuella_j2k.UnsupportedError),
        ):
            with self.subTest(**limits):
                with self.assertRaises(exception):
                    open_file(io.BytesIO(self.data), **limits)
        for argument in (None, 7, self.data):
            with self.subTest(source=type(argument).__name__):
                with self.assertRaises(TypeError):
                    open_file(argument)

    def test_storage_is_told_from_an_overflow_and_from_damage(self):
        class Alike:
            """A file of boxes that are all alike, of which only the headers are read."""

            def __init__(self, length, size, boxes=1):
                self.header = struct.pack(">I4sQ", length, b"jp2h", size)
                self.size = size
                self.end = size * boxes
                self.offset = 0

            def seek(self, offset, whence=os.SEEK_SET):
                self.offset = self.end + offset if whence == os.SEEK_END else offset
                return self.offset

            def tell(self):
                return self.offset

            def read(self, size):
                start = self.offset % self.size
                return self.header[start : start + size]

        def refusal(*boxes):
            with self.assertRaises(emuella_j2k.J2kError) as raised:
                emuella_j2k.SourceFileDecoder(
                    Alike(*boxes), max_boxes=1 << 17, max_bytes=(1 << 64) - 1
                )
            return type(raised.exception)

        self.assertTrue(
            issubclass(emuella_j2k.AllocationFailedError, emuella_j2k.ResourceLimitError)
        )
        # No machine of 64 bits has an address space of 2^48 bytes to give.
        self.assertIs(
            refusal(0xFFFFFFF8, 0xFFFFFFF8, 1 << 16), emuella_j2k.AllocationFailedError
        )
        self.assertIs(refusal(0xFFFFFFF8, 0xFFFFFFF8, 1 << 18), emuella_j2k.ResourceLimitError)
        # A length that overflows, and one that is damaged.
        self.assertIs(refusal(1, 1 << 40), emuella_j2k.InvalidInputError)
        self.assertIs(refusal(7, 1 << 40), emuella_j2k.InvalidInputError)

    def test_requests(self):
        decoder = emuella_j2k.SourceFileDecoder(io.BytesIO(self.data))
        for kwargs in (
            {"mode": "pixels"},
            {"component_domain": "native"},
            {"mode": "rendered", "component_domain": "codestream"},
            {"max_quality_layers": 0},
            {"region": (0, 0, 0, 1)},
            {"components": [9]},
            {"mode": "rendered", "any_icc_profile": "relative"},
        ):
            with self.subTest(**{key: str(value) for key, value in kwargs.items()}):
                for call in (decoder.decode, decoder.describe):
                    with self.assertRaises(emuella_j2k.InvalidArgumentError):
                        call(**kwargs)
        with self.assertRaises(emuella_j2k.ResourceLimitError):
            decoder.decode(max_output_samples=1)
        with self.assertRaises(TypeError):
            decoder.describe(cancel=emuella_j2k.CancelFlag())


if __name__ == "__main__":
    unittest.main()
