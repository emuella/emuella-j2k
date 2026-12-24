"""Reading JPX files with the Python binding.

The files are project-authored, and the facade's answers for each are in
`jpx.json`: `examples/support/jpx_answers.rs` of the test support says how.
"""

import json
import os
import pathlib
import threading
import unittest
import warnings

import numpy

import emuella_j2k

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
RULES = {
    "minor_version",
    "requirements_after_file_type",
    "fragments_listed",
    "baseline_fragment_order",
    "baseline_header_position",
    "cross_reference_place",
    "extension_metadata_place",
}
ERRORS = (
    emuella_j2k.InvalidInputError,
    emuella_j2k.UnsupportedError,
    emuella_j2k.ResourceLimitError,
    emuella_j2k.InvalidArgumentError,
)


def spelt(value):
    """`value` as the answers have it."""
    if isinstance(value, bytes):
        return {"bytes": value.hex()}
    if isinstance(value, dict):
        return {key: spelt(one) for key, one in value.items()}
    if isinstance(value, (list, tuple)):
        return [spelt(one) for one in value]
    return value


def quietly(data, **limits):
    """A file whose departures are looked at elsewhere."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", emuella_j2k.JpxDepartureWarning)
        return emuella_j2k.JpxFile(data, **limits)


def seen(image):
    return (
        (image.width, image.height, image.color_model),
        [(array.dtype.str, array.shape, array.tobytes()) for array in image.planes],
    )


class Fixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if FIXTURES is None:
            raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
        cls.root = pathlib.Path(FIXTURES)
        answers = json.loads((cls.root / "jpx.json").read_text(encoding="utf-8"))
        cls.answers = {one["name"]: one for one in answers["fixtures"]}

    def data(self, name):
        return (self.root / f"{name}.jpx").read_bytes()

    def each(self):
        for name, answers in self.answers.items():
            with self.subTest(file=name):
                yield answers, quietly(self.data(name))

    def refused(self, answer, call):
        """Whether `answer` is a refusal, which `call` then makes too."""
        if "error" not in answer:
            return False
        expected = answer["error"]
        with self.assertRaises(emuella_j2k.J2kError) as raised:
            call()
        self.assertEqual(type(raised.exception).__name__, expected["exception"])
        self.assertEqual(
            getattr(raised.exception, "feature", None), expected["feature"]
        )
        return True

    def assert_image(self, answer, image):
        for name in ("width", "height", "color_model"):
            self.assertEqual(getattr(image, name), answer[name])
        packed = (self.root / answer["planes"]).read_bytes()
        self.assertEqual(len(image.planes), len(answer["components"]))
        offset = 0
        for plane, component in zip(image.planes, answer["components"]):
            expected = numpy.frombuffer(
                packed,
                dtype=component["dtype"],
                count=component["width"] * component["height"],
                offset=offset,
            )
            offset += expected.nbytes
            shape = (component["height"], component["width"])
            self.assertEqual(plane.dtype, expected.dtype)
            numpy.testing.assert_array_equal(plane, expected.reshape(shape))
        self.assertEqual(offset, len(packed))


class FacadeParity(Fixtures):
    def test_files_are_described(self):
        for answers, file in self.each():
            self.assertEqual(spelt(file.info), answers["info"])
            self.assertEqual(spelt(file.departures), answers["info"]["departures"])

    def test_codestreams_are_described_and_read(self):
        for answers, file in self.each():
            self.assertEqual(file.info["codestreams"], len(answers["codestreams"]))
            for index, answer in enumerate(answers["codestreams"]):
                self.assertEqual(spelt(file.codestream(index)), answer["info"])
                read = lambda: file.read_codestream(index)
                if not self.refused(answer["bytes"], read):
                    self.assertEqual(spelt(read()), answer["bytes"])

    def test_layers_are_described_and_rendered(self):
        for answers, file in self.each():
            self.assertEqual(file.info["layer_count"], len(answers["layers"]))
            for index, answer in enumerate(answers["layers"]):
                self.assertEqual(spelt(file.layer(index)), answer["info"])
                decode = lambda: file.decode_layer(index)
                if not self.refused(answer["decode"], decode):
                    self.assert_image(answer["decode"], decode())

    def test_instructions_are_listed(self):
        for answers, file in self.each():
            for answer in answers["instructions"]:
                place = {key: answer[key] for key in ("extension", "group")}
                expected = answer["instructions"]
                found = file.instructions(answer["set"], **place)
                self.assertEqual(spelt(found), expected)
                for start in range(len(expected) + 2):
                    for count in (0, 1, 2**63):
                        found = file.instructions(
                            answer["set"], start=start, count=count, **place
                        )
                        self.assertEqual(spelt(found), expected[start : start + count])

    def test_metadata_is_listed(self):
        for answers, file in self.each():
            boxes = [answer["box"] for answer in answers["metadata"]]
            self.assertEqual(spelt(file.metadata()), boxes)
            for index, answer in enumerate(answers["metadata"]):
                found = [file.entities(index, one) for one in range(3)]
                self.assertEqual(spelt(found), answer["entities"])
                self.assertEqual(spelt(file.entities(index)), answer["entities"][0])
            self.assertIsNone(file.entities(len(boxes)))

    def test_threads_are_composed(self):
        for answers, file in self.each():
            for thread, answer in enumerate(answers["threads"]):
                if self.refused(answer, lambda: file.compose(thread)):
                    continue
                frames = file.compose(thread)
                self.assertIs(iter(frames), frames)
                for expected in answer["frames"]:
                    if self.refused(expected, lambda: next(frames)):
                        continue
                    frame = next(frames)
                    self.assertEqual(frame.duration, expected["duration"])
                    self.assertEqual(frame.start, expected["start"])
                    self.assert_image(expected["image"], frame.image)
                if answer["ended"]:
                    # Also after a refusal, and for good.
                    self.assertEqual(list(frames), [])
                    self.assertEqual(list(frames), [])

    def test_the_files_have_what_the_tests_are_for(self):
        answers = self.answers.values()
        found = {
            departure["rule"]
            for answer in answers
            for departure in answer["info"]["departures"]
        }
        self.assertEqual(found, RULES)
        layers = [layer for answer in answers for layer in answer["layers"]]
        methods = {
            color["method"]
            for layer in layers
            for color in layer["info"]["color_specifications"]
        }
        self.assertEqual(
            methods,
            {"enumerated", "restricted_icc", "any_icc", "vendor", "parameterized"},
        )
        self.assertTrue(any("error" in layer["decode"] for layer in layers))
        # A refusal after pictures, and a picture that waits.
        frames = [
            frame
            for thread in self.answers["presented"]["threads"]
            for frame in thread.get("frames", [])
        ]
        self.assertTrue(any("error" in frame for frame in frames))
        self.assertTrue(any(frame.get("duration", 0) is None for frame in frames))


class Departures(Fixtures):
    def test_opening_a_file_that_breaks_a_rule_warns(self):
        for name, answers in self.answers.items():
            with self.subTest(file=name):
                with warnings.catch_warnings(record=True) as caught:
                    warnings.simplefilter("always")
                    file = emuella_j2k.JpxFile(self.data(name))
                    file.info, file.metadata()
                broken = answers["info"]["departures"]
                self.assertEqual(len(caught), bool(broken))
                for warning in caught:
                    self.assertIs(warning.category, emuella_j2k.JpxDepartureWarning)
                    self.assertEqual(warning.filename, __file__)
                    for one in broken:
                        self.assertIn(one["message"], str(warning.message))
                        self.assertIn(one["clause"], str(warning.message))

    def test_the_warning_can_be_an_error(self):
        with warnings.catch_warnings():
            warnings.simplefilter("error", emuella_j2k.JpxDepartureWarning)
            with self.assertRaises(emuella_j2k.JpxDepartureWarning):
                emuella_j2k.JpxFile(self.data("minor_version"))

    def test_the_samples_are_those_without_the_break(self):
        for broken, whole in (
            ("baseline_header_position", "still"),
            ("baseline_fragment_order", "pieces"),
            ("minor_version", "still"),
            ("requirements_after_file_type", "still"),
        ):
            with self.subTest(file=broken):
                files = [quietly(self.data(name)) for name in (broken, whole)]
                images = [seen(file.decode_layer(0)) for file in files]
                self.assertEqual(images[0], images[1])

    def test_a_reader_of_jp2_files_gives_no_list(self):
        """The caller chooses the reader of a file that is of both formats."""
        data = self.data("minor_version")
        decoder = emuella_j2k.Decoder(data)
        self.assertEqual(decoder.info["format"], "jp2")
        self.assertNotIn("departures", decoder.info)
        file = quietly(data)
        self.assertEqual([one["rule"] for one in file.departures], ["minor_version"])
        self.assertEqual(
            seen(decoder.decode(mode="rendered")), seen(file.decode_layer(0))
        )


class Requests(Fixtures):
    def test_a_codestream_is_decoded_by_itself(self):
        file = quietly(self.data("still"))
        decoder = emuella_j2k.Decoder(file.read_codestream(0))
        planes = decoder.decode(mode="components").planes
        y, x = numpy.mgrid[:3, :5]
        for component, plane in enumerate(planes):
            numpy.testing.assert_array_equal(plane, 40 * component + 17 * x + 30 * y)

    def test_a_palette_and_an_opacity_channel_are_applied(self):
        image = quietly(self.data("described")).decode_layer(0)
        y, x = numpy.mgrid[:4, :4]
        entry = (x + y) % 3
        red, green, blue, opacity = image.planes
        numpy.testing.assert_array_equal(red, numpy.array([250, 30, 50])[entry])
        numpy.testing.assert_array_equal(green, 200 - 20 * x - 9 * y)
        numpy.testing.assert_array_equal(blue, numpy.array([20, 40, 230])[entry])
        # A sample of four bits for each two by two of the others.
        numpy.testing.assert_array_equal(opacity, 5 * (x // 2) + 6 * (y // 2))

    def test_a_number_beyond_the_last_is_refused(self):
        file = quietly(self.data("presented"))
        for call in (
            lambda: file.codestream(9),
            lambda: file.read_codestream(9),
            lambda: file.layer(9),
            lambda: file.decode_layer(9),
            lambda: file.instructions(4),
            lambda: file.instructions(0, extension=2, group=0),
            lambda: file.instructions(0, extension=0, group=2),
            lambda: file.instructions(1, extension=0, group=0),
            lambda: file.instructions(0, extension=0),
            lambda: file.instructions(0, group=0),
            lambda: quietly(self.data("still")).instructions(0),
            lambda: file.compose(3),
        ):
            self.assertRaises(emuella_j2k.InvalidArgumentError, call)
        self.assertRaises(OverflowError, file.layer, -1)
        self.assertRaises(TypeError, file.decode_layer, 0, 1)
        self.assertRaises(TypeError, file.compose, 0, 1)

    def test_limits_are_kept(self):
        data = self.data("presented")
        limit = emuella_j2k.ResourceLimitError
        self.assertRaises(limit, quietly, data, max_boxes=8)
        pieces = quietly(self.data("pieces"), max_bytes=40)
        self.assertRaises(limit, pieces.read_codestream, 0)
        self.assertRaises(limit, pieces.decode_layer, 0)
        file = quietly(data)
        self.assertRaises(limit, file.decode_layer, 0, max_output_samples=5)
        for limits in (
            {"max_frame_instructions": 1},
            {"max_frame_samples": 10},
            {"max_held_samples": 5},
            {"max_output_samples": 5},
        ):
            with self.subTest(limits=limits), self.assertRaises(limit):
                list(file.compose(**limits))

    def test_the_icc_options_are_those_of_the_decoder(self):
        file = quietly(self.data("still"))
        for call in (file.decode_layer, lambda index, **options: file.compose(**options)):
            with self.assertRaises(emuella_j2k.InvalidArgumentError):
                call(0, any_icc_profile="colorful")
        # They change nothing of a layer without such a profile.
        self.assertEqual(
            seen(file.decode_layer(0, any_icc_profile="perceptual", max_threads=1)),
            seen(file.decode_layer(0)),
        )

    def test_a_file_that_is_no_jpx_file_is_refused(self):
        samples = memoryview(bytes(64)).cast("B", shape=[8, 8])
        encoder = emuella_j2k.Encoder()
        for data in (
            b"",
            encoder.encode(samples),
            encoder.encode_file(samples, emuella_j2k.FileOptions("grayscale")),
        ):
            with self.assertRaises(emuella_j2k.J2kError):
                emuella_j2k.JpxFile(data)
        self.assertRaises(TypeError, emuella_j2k.JpxFile, "a path")


class Ownership(Fixtures):
    def test_the_pictures_outlive_the_file(self):
        frames = quietly(self.data("presented")).compose(1)
        first = next(frames)
        rest = list(frames)
        del frames
        expected = self.answers["presented"]["threads"][1]["frames"]
        for frame, answer in zip([first, *rest], expected, strict=True):
            self.assert_image(answer["image"], frame.image)

    def test_the_file_does_not_change_with_the_callers_bytes(self):
        data = bytearray(self.data("still"))
        file = quietly(bytes(data))
        before = seen(file.decode_layer(0))
        data[:] = bytes(len(data))
        self.assertEqual(seen(file.decode_layer(0)), before)

    def test_threads_share_a_file(self):
        file = quietly(self.data("presented"))
        expected = [seen(file.decode_layer(index)) for index in range(9)]
        found = [None] * 9

        def decode(index):
            found[index] = [seen(file.decode_layer(index)) for _ in range(4)]

        threads = [threading.Thread(target=decode, args=(one,)) for one in range(9)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(found, [[one] * 4 for one in expected])

    def test_threads_share_an_iterator(self):
        """Each picture is given once, whichever thread it goes to."""
        file = quietly(self.data("presented"))
        picture = lambda frame: (frame.start, frame.duration, seen(frame.image))
        expected = [picture(frame) for frame in file.compose(1)]
        for _ in range(8):
            frames, found = file.compose(1), []

            def take():
                for frame in frames:
                    found.append(picture(frame))

            threads = [threading.Thread(target=take) for _ in range(4)]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
            found.sort(key=lambda one: one[0])
            self.assertEqual(found, expected)


class Hostile(Fixtures):
    def use(self, data):
        """Everything that a file gives, each part of which can be refused."""
        limits = {"max_output_samples": 1 << 16}
        try:
            file = quietly(data, max_boxes=1 << 10, max_bytes=1 << 20)
            info = file.info
            file.metadata()
        except ERRORS:
            return False
        for index in range(min(info["codestreams"], 3)):
            file.codestream(index)
            try:
                file.read_codestream(index)
            except ERRORS:
                pass
        for index in range(min(info["layer_count"], 2)):
            file.layer(index)
            try:
                file.decode_layer(index, **limits)
            except ERRORS:
                pass
        try:
            frames = file.compose(max_frame_samples=1 << 16, **limits)
            for _, _ in zip(range(3), frames):
                pass
        except ERRORS:
            pass
        return True

    def test_every_truncation_has_an_answer(self):
        for name in ("described", "presented"):
            data = self.data(name)
            with self.subTest(file=name):
                for length in range(0, len(data), 3):
                    self.use(data[:length])
                with self.assertRaises(emuella_j2k.InvalidInputError):
                    emuella_j2k.JpxFile(data[:-1])

    def test_every_changed_byte_has_an_answer(self):
        """In the boxes, and here and there in the codestreams."""
        read = 0
        for name in ("described", "presented", "pieces"):
            data = self.data(name)
            with self.subTest(file=name):
                for at in range(0, len(data), 5 if name == "pieces" else 7):
                    for change in (0x01, 0x80, 0xFF):
                        changed = bytearray(data)
                        changed[at] ^= change
                        read += self.use(bytes(changed))
        self.assertGreater(read, 0)


if __name__ == "__main__":
    unittest.main()
