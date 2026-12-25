"""Colour conversion by the Python binding against the Rust crate's numbers.

`EMUELLA_PYTHON_FIXTURES` names a directory written by the
`python_binding_fixtures` example of `emuella-j2k-test-support`. Its folder
`colour` has ICC profiles of every kind that the tests of `emuella-j2k-icc`
build, and `colour.json` what that crate says of them and gives for some colours.
"""

import json
import os
import pathlib
import signal
import subprocess
import sys
import threading
import time
import unittest
import warnings

import numpy

import emuella_j2k
from emuella_j2k import IccProfile

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
OUTPUTS = ("srgb", "linear_srgb", "xyz")


def setUpModule():
    if not FIXTURES:
        raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")


def fixture(name):
    return (pathlib.Path(FIXTURES) / "colour" / name).read_bytes()


def answers():
    return json.loads(fixture("colour.json"))


def options(case):
    names = ("intent", "black_point_compensation")
    return {name: case[name] for name in names}


class Colour(unittest.TestCase):
    def refused(self, error, call):
        """`call` raises exactly the exception that `error` describes."""
        with self.assertRaises(emuella_j2k.J2kError) as caught:
            call()
        self.assertIs(type(caught.exception), getattr(emuella_j2k, error["exception"]))
        self.assertEqual(str(caught.exception), error["message"])
        self.assertEqual(getattr(caught.exception, "feature", None), error["feature"])

    def invalid(self, text, *arguments, **keywords):
        """The profile refuses these arguments and says `text` of them."""
        with self.assertRaises(emuella_j2k.InvalidArgumentError) as caught:
            self.profile("matrix-gamma.icc").convert(*arguments, **keywords)
        self.assertIn(text, str(caught.exception))

    def profile(self, name):
        return IccProfile(fixture(name))


class AnswersOfRust(Colour):
    def test_every_profile_gives_the_same_numbers(self):
        converted = 0
        for expected in answers()["profiles"]:
            with self.subTest(profile=expected["file"]):
                profile = self.profile(expected["file"])
                colors = expected["colors"]
                info = expected["info"]
                self.assertEqual(profile.info, info | {"version": tuple(info["version"])})
                self.assertEqual(len(expected["cases"]), 8)
                for case in expected["cases"]:
                    for output in OUTPUTS:
                        self.check(profile, colors, case, output)
                        converted += output in case
        self.assertGreater(converted, 1500)

    def check(self, profile, colors, case, output):
        def convert(colors):
            return profile.convert(colors, output, **options(case))

        array = numpy.array(colors)
        if "error" in case:
            self.refused(case["error"], lambda: convert(array))
            self.refused(case["error"], lambda: convert(colors[0]))
            return
        found = convert(array)
        self.assertEqual(found.dtype, numpy.float64)
        self.assertEqual(found.tolist(), case[output])
        # One colour by itself, from a list and from an array of one dimension.
        found = convert(colors[-1])
        self.assertIs(type(found), tuple)
        self.assertEqual(list(found), case[output][-1])
        self.assertEqual(convert(array[-1]).tolist(), case[output][-1])

    def test_damaged_headers_and_tables_of_tags_are_refused(self):
        refused = answers()["refused"]
        self.assertGreater(len(refused), 20)
        for expected in refused:
            with self.subTest(profile=expected["file"]):
                data = fixture(expected["file"])
                self.refused(expected["error"], lambda: IccProfile(data))

    def test_damaged_profiles_have_the_same_answers(self):
        """One byte changed in three ways each, and the end cut off everywhere."""
        for damaged in answers()["damaged"]:
            data = fixture(damaged["file"])
            color = damaged["colors"][2]

            def convert(data):
                profile = IccProfile(data)
                channels = profile.info["channels"]
                return profile.convert(color[:channels], "linear_srgb", **options(damaged))

            def check(data, expected):
                if isinstance(expected, dict):
                    self.refused(expected, lambda: convert(data))
                else:
                    self.assertEqual(list(convert(data)), expected)

            for at, bits, expected in damaged["changes"]:
                with self.subTest(profile=damaged["file"], at=at, bits=bits):
                    changed = bytearray(data)
                    changed[at] ^= bits
                    check(bytes(changed), expected)
            self.assertEqual(len(damaged["cut"]), len(data))
            for length, expected in enumerate(damaged["cut"]):
                with self.subTest(profile=damaged["file"], length=length):
                    self.assertIsInstance(expected, dict)
                    size = length.to_bytes(4, "big") if length >= 4 else data[:length]
                    check(size + data[4:length], expected)

    def test_the_profile_of_a_file_renders_it(self):
        """The colours of a file's components are those of its rendering."""
        data = (pathlib.Path(FIXTURES) / "any-icc.jph").read_bytes()
        (found,) = emuella_j2k.read_file_icc_profiles(data)
        profile = IccProfile(found["profile"])
        self.assertEqual(profile.info["color_space"], "cmyk")
        decoder = emuella_j2k.Decoder(data)
        inks = numpy.stack(decoder.decode().planes, axis=-1) / 255
        for intent in ("perceptual", "media_relative_colorimetric", "saturation"):
            for compensated in (False, True):
                rendered = decoder.decode(
                    mode="rendered",
                    any_icc_profile=intent,
                    icc_black_point_compensation=compensated,
                )
                colors = profile.convert(
                    inks, intent=intent, black_point_compensation=compensated
                )
                self.assertEqual(colors.shape, (16, 16, 3))
                expected = numpy.stack(rendered.planes, axis=-1)
                numpy.testing.assert_array_equal(numpy.floor(colors * 255 + 0.5), expected)


class Arrays(Colour):
    def setUp(self):
        self.inks = self.profile("inks-lab-lut16.icc")
        generator = numpy.random.default_rng(5)
        self.image = generator.random((6, 5, 4))
        self.expected = numpy.array(
            [[self.inks.convert(tuple(color)) for color in row] for row in self.image.tolist()]
        )

    def test_every_dimension_but_the_last_is_kept(self):
        for shape in [(30,), (2, 3, 5), (1,) * 30 + (30,)]:
            found = self.inks.convert(self.image.reshape(shape + (4,)))
            self.assertEqual(found.shape, shape + (3,))
            numpy.testing.assert_array_equal(found.reshape(6, 5, 3), self.expected)
        for shape in [(0, 4), (3, 0, 4), (0, 1 << 40, 4)]:
            # Reshaped, since numpy before 1.23 has no storage for the zeros of
            # such a shape as the last.
            found = self.inks.convert(numpy.zeros(0).reshape(shape))
            self.assertEqual(found.shape, shape[:-1] + (3,))
            self.assertEqual(found.dtype, numpy.float64)
        grey = self.profile("grey-input-xyz.icc")
        self.assertEqual(grey.convert(numpy.zeros((2, 3, 1))).shape, (2, 3, 3))

    def test_arrays_of_any_layout(self):
        wide = numpy.zeros((12, 15, 8))
        wide[::2, ::3, ::2] = self.image
        swapped = self.image.astype(self.image.dtype.newbyteorder())
        fixed = self.image.copy()
        fixed.flags.writeable = False
        cases = {
            "strides": wide[::2, ::3, ::2],
            "backwards": self.image[::-1, :, ::-1].copy()[::-1, :, ::-1],
            "columns first": numpy.asfortranarray(self.image),
            "other byte order": swapped,
            "read-only": fixed,
            "moved axis": numpy.moveaxis(numpy.moveaxis(self.image, 2, 0).copy(), 0, 2),
            "a subclass": self.image.view(numpy.ma.MaskedArray),
        }
        for name, image in cases.items():
            with self.subTest(layout=name):
                before = image.copy()
                found = self.inks.convert(image)
                numpy.testing.assert_array_equal(found, self.expected)
                numpy.testing.assert_array_equal(image, before)
                self.assertIs(type(found), numpy.ndarray)
                self.assertTrue(found.flags.writeable)

    def test_narrow_floats_are_converted_exactly(self):
        for dtype in ("<f2", ">f2", "<f4", ">f4"):
            narrow = self.image.astype(dtype)
            expected = self.inks.convert(narrow.astype(numpy.float64))
            numpy.testing.assert_array_equal(self.inks.convert(narrow), expected)

    def test_only_srgb_is_clipped(self):
        """A dark colour under compensation and one outside the gamut."""
        profile = self.profile("matrix-powers.icc")
        colors = numpy.array([[0.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 1.0, 0.0]])
        keywords = {"intent": "saturation", "black_point_compensation": True}
        linear = profile.convert(colors, "linear_srgb", **keywords)
        self.assertLess(linear.min(), 0)
        self.assertGreater(linear.max(), 1)
        self.assertLess(profile.convert(colors, "xyz", **keywords).min(), 0)
        encoded = profile.convert(colors, "srgb", **keywords)
        self.assertTrue((encoded[linear <= 0] == 0).all())
        # The encoding of 1 is less by the error of its last operation.
        self.assertLessEqual(encoded.max(), 1)
        self.assertTrue((encoded[linear >= 1] > 1 - 1e-15).all())

    def test_a_list_takes_whatever_is_a_number(self):
        expected = self.inks.convert([0.0, 1.0, 0.5, 0.25])
        for color in [
            (0, 1, 0.5, 0.25),
            [numpy.float32(0), numpy.int64(1), numpy.float16(0.5), numpy.array(0.25)],
        ]:
            self.assertEqual(self.inks.convert(color), expected)


class Refusals(Colour):
    def test_wrong_shapes(self):
        for shape in [(), (0,), (2,), (4,), (3, 4), (3, 1), (4, 3, 0)]:
            self.invalid("the 3 channels of the profile", numpy.zeros(shape))
        self.invalid("its shape is (3, 4)", numpy.zeros((3, 4)))
        for color in [(), [0.5], [0.5] * 4, [0.5] * 1000]:
            self.invalid("a color of this profile has 3 numbers", color)

    def test_wrong_types(self):
        for dtype in ("uint8", "int32", "bool", "complex64", "O", "U1", "M8[s]"):
            with self.subTest(dtype=dtype):
                self.invalid("float16, float32 and float64", numpy.zeros((2, 3), dtype))
        if numpy.dtype("longdouble").itemsize > 8:
            self.invalid("float16, float32 and float64", numpy.zeros((2, 3), "longdouble"))
        for colors in (None, 0.5, "rgb", b"rgb", {0.5}, range(3), iter([0.5] * 3)):
            self.invalid("neither a list or tuple of numbers nor a numpy array", colors)
        self.invalid("channel 1 is not a number", [0.5, "0.5", 0.5])
        self.invalid("channel 0 is not a number", [[0.5] * 3] * 3)
        self.invalid("channel 2 is not a number", (0, 1, 10**400))
        for keywords in ({"output": 1}, {"intent": None}, {"black_point_compensation": "no"}):
            with self.assertRaises(TypeError):
                self.profile("matrix-gamma.icc").convert([0.5] * 3, **keywords)
        for data in (None, "profile", 5, numpy.zeros(4)):
            with self.assertRaises(TypeError):
                IccProfile(data)

    def test_values_outside_the_range(self):
        nan, infinite = float("nan"), float("inf")
        above = numpy.nextafter(1.0, 2.0)
        for value in (above, -5e-324, 255.0, nan, infinite, -infinite):
            self.invalid("the number at [1] is", [0.5, value, 0.5])
            image = numpy.full((4, 5, 3), 0.5)
            image[2, 3, 1] = value
            image[3, 0, 0] = value
            self.invalid("the number at [2, 3, 1] is", image)
        self.invalid("the number at [2] is 1.5, and must be 0 to 1", numpy.array([0, 1, 1.5]))
        # A zero with a sign is a zero.
        profile = self.profile("matrix-gamma.icc")
        self.assertEqual(profile.convert([-0.0] * 3), profile.convert([0.0] * 3))

    def test_wrong_names(self):
        color = [0.5] * 3
        self.invalid("'srgb', 'linear_srgb', 'xyz'", color, "sRGB")
        self.invalid("'icc_absolute_colorimetric'", color, intent="relative")
        with self.assertRaises(TypeError):
            self.profile("matrix-gamma.icc").convert(color, "srgb", "perceptual")

    def test_an_exception_of_a_number_is_kept(self):
        class Number:
            def __float__(self):
                raise KeyError("its own")

        with self.assertRaisesRegex(KeyError, "its own"):
            self.profile("matrix-gamma.icc").convert([0.5, Number(), 0.5])

    def test_curves_that_are_not_evaluated(self):
        """Without a table, such a profile lacks the tag of one."""
        for name, at, field in (
            ("matrix-gamma", 12, b"prtr"),
            ("matrix-gamma", 12, b"spac"),
            ("matrix-gamma", 16, b"CMYK"),
            ("matrix-gamma", 20, b"Lab "),
            ("grey-input-xyz", 12, b"spac"),
        ):
            with self.subTest(name=name, field=field):
                data = bytearray((pathlib.Path(FIXTURES) / "colour" / f"{name}.icc").read_bytes())
                data[at : at + 4] = field
                profile = emuella_j2k.IccProfile(bytes(data))
                with self.assertRaisesRegex(emuella_j2k.InvalidInputError, "'A2B0'"):
                    profile.convert([0.5] * profile.info["channels"])

    def test_storage_that_cannot_be_had(self):
        # The copy of the second is larger than any array can be, and so is the
        # result of the last, which has no numbers but counts as if it had.
        for name, image in (
            ("matrix-gamma.icc", numpy.broadcast_to(numpy.float64(0.5), (1 << 46, 3))),
            ("matrix-gamma.icc", numpy.broadcast_to(numpy.float16(0.5), (1 << 60, 3))),
            ("grey-input-xyz.icc", numpy.zeros(0).reshape(0, 1 << 59, 1)),
        ):
            with self.subTest(shape=image.shape):
                with self.assertRaises(emuella_j2k.AllocationFailedError):
                    self.profile(name).convert(image)


class Interpreter(Colour):
    def test_one_colour_needs_no_numpy(self):
        script = """
import sys
sys.modules["numpy"] = None  # an import of numpy now fails
from emuella_j2k import IccProfile
profile = IccProfile(open(sys.argv[1], "rb").read())
print(profile.info["channels"], profile.convert([0.5, 0.5, 0.25], "xyz"))
try:
    profile.convert(0.5)
except ImportError:
    print("refused")
"""
        path = pathlib.Path(FIXTURES) / "colour" / "matrix-gamma.icc"
        found = subprocess.run(
            [sys.executable, "-c", script, str(path)],
            check=True,
            capture_output=True,
            text=True,
        )
        expected = self.profile("matrix-gamma.icc").convert([0.5, 0.5, 0.25], "xyz")
        self.assertEqual(found.stdout.split("\n")[:2], [f"3 {expected}", "refused"])

    def test_threads_share_a_profile(self):
        profile = self.profile("inks-lab-lut16.icc")
        image = numpy.random.default_rng(6).random((200, 100, 4))
        expected = [profile.convert(image, output) for output in OUTPUTS]
        found = [None] * 9

        def convert(slot):
            found[slot] = profile.convert(image, OUTPUTS[slot % 3])

        threads = [threading.Thread(target=convert, args=(slot,)) for slot in range(9)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        for slot, colors in enumerate(found):
            numpy.testing.assert_array_equal(colors, expected[slot % 3])

    def test_a_thread_can_change_the_shape_of_the_array(self):
        """The place of a refused number is that in the array as it was copied,
        whatever another thread does to the caller's while it is searched."""
        profile = self.profile("matrix-gamma.icc")
        count = 400_000
        numbers = numpy.full((count, 3), 0.5)
        numbers[-1, -1] = numpy.nan
        others = []

        def place(colors):
            with self.assertRaises(emuella_j2k.InvalidArgumentError) as caught:
                profile.convert(colors)
            return str(caught.exception)

        def change(colors, delay):
            time.sleep(delay)
            with warnings.catch_warnings():
                # Later releases of numpy advise against it.
                warnings.simplefilter("ignore")
                colors.shape = (3 * count,)
            # Arrays that take the storage of the old shape.
            others[:] = [numpy.zeros(0) for _ in range(20)]

        start = time.perf_counter()
        expected = place(numbers)
        taken = time.perf_counter() - start
        self.assertIn(f"the number at [{count - 1}, 2] is NaN", expected)
        for trial in range(30):
            colors = numbers.copy()
            thread = threading.Thread(target=change, args=(colors, taken * trial / 30))
            thread.start()
            found = place(colors)
            thread.join()
            if "its shape is" not in found:  # changed before it was copied
                self.assertEqual(found, expected)

    def slow(self, seconds):
        """A profile of many channels, and an array that it takes this long to
        convert."""
        profile = self.profile("fifteen-lab-lut16.icc")
        colors = numpy.full((1, 15), 0.5)
        while True:
            start = time.perf_counter()
            profile.convert(colors)
            taken = time.perf_counter() - start
            if taken > 0.1:
                return profile, numpy.full((int(len(colors) * seconds / taken), 15), 0.5)
            colors = numpy.repeat(colors, 4, axis=0)

    def test_the_lock_is_not_held(self):
        profile, colors = self.slow(1.0)
        times = []

        def convert():
            times.append(time.perf_counter())
            profile.convert(colors)
            times.append(time.perf_counter())

        thread = threading.Thread(target=convert)
        thread.start()
        ticks = []
        while thread.is_alive():
            time.sleep(0.005)
            ticks.append(time.perf_counter())
        thread.join()
        start, end = times
        quarter = (end - start) / 4
        between = [tick for tick in ticks if start + quarter < tick < end - quarter]
        self.assertGreater(len(between), 4)

    def test_a_signal_ends_a_long_conversion(self):
        class Stop(Exception):
            pass

        def stop(*_):
            raise Stop

        profile, colors = self.slow(20.0)
        previous = signal.signal(signal.SIGINT, stop)
        self.addCleanup(signal.signal, signal.SIGINT, previous)
        timer = threading.Timer(0.5, signal.raise_signal, [signal.SIGINT])
        start = time.perf_counter()
        timer.start()
        with self.assertRaises(Stop):
            profile.convert(colors)
        self.assertLess(time.perf_counter() - start, 10)
        timer.join()


if __name__ == "__main__":
    unittest.main()
