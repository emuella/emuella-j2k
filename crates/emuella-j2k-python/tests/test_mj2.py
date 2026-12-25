"""Reading Motion JPEG 2000 files with the Python binding.

The files are project-authored, and the facade's answers for each are in
`mj2.json`: `examples/support/mj2_answers.rs` of the test support says how.
"""

import io
import json
import os
import pathlib
import sys
import tempfile
import threading
import unittest

import numpy

import emuella_j2k

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
ERRORS = (
    emuella_j2k.InvalidInputError,
    emuella_j2k.UnsupportedError,
    emuella_j2k.ResourceLimitError,
    emuella_j2k.InvalidArgumentError,
)
PICTURES = ("frame", "first_field", "second_field", "top_field", "bottom_field")


def spelt(value):
    """`value` as the answers have it."""
    if isinstance(value, bytes):
        return {"bytes": value.hex()}
    if isinstance(value, dict):
        return {key: spelt(one) for key, one in value.items()}
    if isinstance(value, (list, tuple)):
        return [spelt(one) for one in value]
    return value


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
        cls.answers = json.loads((cls.root / "mj2.json").read_text(encoding="utf-8"))
        cls.fixtures = {one["name"]: one for one in cls.answers["fixtures"]}

    def data(self, name):
        return (self.root / f"{name}.mj2").read_bytes()

    def movie(self, name):
        return emuella_j2k.Mj2Movie(self.data(name))

    def each_track(self):
        for name, answers in self.fixtures.items():
            if "error" in answers:
                continue
            movie = self.movie(name)
            for answer in answers["tracks"]:
                number = answer["info"]["id"]
                with self.subTest(file=name, track=number):
                    yield movie, number, answer

    def refused(self, answer, call):
        """Whether `answer` is a refusal, which `call` then makes too."""
        if not isinstance(answer, dict) or "error" not in answer:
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
    def test_files_are_described_or_refused(self):
        refusals = 0
        for name, answer in self.fixtures.items():
            with self.subTest(file=name):
                if self.refused(answer, lambda: self.movie(name)):
                    refusals += 1
                    continue
                self.assertEqual(spelt(self.movie(name).info), answer["info"])
        self.assertGreater(refusals, 5)

    def test_tracks_are_described(self):
        media = set()
        for movie, number, answer in self.each_track():
            self.assertEqual(spelt(movie.track(number)), answer["info"])
            media.add(answer["info"]["media"])
        self.assertEqual(media, {"video", "audio", "other"})

    def test_samples_are_listed_with_their_bytes(self):
        for movie, number, answer in self.each_track():
            if self.refused(answer["samples"], lambda: movie.sample(number, 0)):
                self.refused(answer["data"], lambda: movie.sample_data(number, 0))
                continue
            samples = answer["samples"]
            data = bytes.fromhex(answer["data"]["bytes"])
            self.assertEqual(movie.track(number)["sample_count"], len(samples))
            self.assertEqual(movie.sample_data(number, 0, len(samples)), data)
            start = 0
            for index, sample in enumerate(samples):
                self.assertEqual(spelt(movie.sample(number, index)), sample)
                end = start + sample["length"]
                self.assertEqual(movie.sample_data(number, index), data[start:end])
                start = end

    def test_what_a_track_shows_at_a_time(self):
        times = self.answers["times"]
        for movie, number, answer in self.each_track():
            self.assertEqual(len(answer["shown"]), times["count"])
            for index, expected in enumerate(answer["shown"]):
                place = (number, index * times["step"], times["timescale"])
                if not self.refused(expected, lambda: movie.sample_at(*place)):
                    self.assertEqual(spelt(movie.sample_at(*place)), expected)

    def test_frames_are_decoded(self):
        images = refusals = 0
        for movie, number, answer in self.each_track():
            for index, pictures in enumerate(answer["frames"]):
                self.assertEqual(set(pictures), set(PICTURES))
                for picture, results in pictures.items():
                    for case, expected in zip(self.answers["cases"], results, strict=True):
                        region = case["region"] and tuple(case["region"])
                        options = {**case, "region": region, "picture": picture}
                        decode = lambda: movie.decode(number, index, **options)
                        if self.refused(expected, decode):
                            refusals += 1
                        else:
                            self.assert_image(expected, decode())
                            images += 1
        self.assertGreater(images, 0)
        self.assertGreater(refusals, 0)


class Requests(Fixtures):
    def test_a_frame_by_the_time_that_shows_it(self):
        movie = self.movie("described")
        self.assertIsNone(movie.sample_at(1, 0, 600))
        shown = movie.sample_at(1, 21, movie.info["timescale"])
        self.assertEqual(shown["edit"], 1)
        frame = movie.decode(1, shown["sample"]["index"])
        self.assertEqual((frame.width, frame.height), (9, 6))

    def test_only_the_start_of_the_last_frame_is_certain(self):
        movie = self.movie("no_end")
        shown = movie.sample_at(1, 4004, 60_000)
        self.assertEqual((shown["media_time"], shown["sample"]["index"]), (2002, 2))
        for time in (4005, 4006):
            with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
                movie.sample_at(1, time, 60_000)
            self.assertEqual(raised.exception.feature, "input_format")

    def test_a_number_beyond_the_last_is_refused(self):
        movie = self.movie("described")
        frames = movie.track(1)["sample_count"]
        sounds = movie.track(2)["sample_count"]
        for call in (
            lambda: movie.track(0),
            lambda: movie.track(4),
            lambda: movie.sample(4, 0),
            lambda: movie.sample(1, frames),
            lambda: movie.sample_data(4, 0),
            lambda: movie.sample_data(2, sounds),
            lambda: movie.sample_data(2, 1, sounds),
            lambda: movie.sample_data(2, 1, 2**32 - 1),
            lambda: movie.sample_data(2, 2**32 - 1, 2**32 - 1),
            lambda: movie.sample_at(4, 0, 1),
            lambda: movie.sample_at(1, 0, 0),
            lambda: movie.decode(4, 0),
            lambda: movie.decode(1, frames),
            lambda: movie.decode(1, 0, picture="third_field"),
            lambda: movie.decode(1, 0, picture="top_field"),
            lambda: movie.decode(1, 0, mode="colorful"),
            lambda: movie.decode(1, 0, region=(9, 0, 1, 1)),
            lambda: movie.decode(1, 0, mode="rendered", any_icc_profile="colorful"),
        ):
            self.assertRaises(emuella_j2k.InvalidArgumentError, call)
        self.assertEqual(movie.sample_data(2, sounds, 0), b"")
        self.assertRaises(OverflowError, movie.track, -1)
        self.assertRaises(TypeError, movie.decode, 1, 0, "frame")

    def test_limits_are_kept(self):
        limit = emuella_j2k.ResourceLimitError
        data = self.data("plain")
        movie = emuella_j2k.Mj2Movie(data, max_file_bytes=len(data))
        self.assertRaises(limit, movie.decode, 1, 0, max_output_samples=5)
        sources = (data, io.BytesIO(data), self.root / "plain.mj2")
        for source in sources:
            with self.assertRaises(limit) as raised:
                emuella_j2k.Mj2Movie(source, max_file_bytes=len(data) - 1)
            self.assertIn("max_file_bytes", str(raised.exception))

    def test_a_frame_is_decoded_as_its_own_codestream(self):
        movie = self.movie("plain")
        data = movie.sample_data(1, 1)
        plane = emuella_j2k.Decoder(data[data.index(b"\xff\x4f\xff\x51") :]).decode().planes[0]
        numpy.testing.assert_array_equal(movie.decode(1, 1).planes[0], plane)


class Sources(Fixtures):
    def test_a_file_comes_from_bytes_a_path_or_a_file_object(self):
        path = self.root / "fields.mj2"
        expected = self.movie("fields")
        with open(path, "rb") as file:
            file.seek(7)
            movies = [
                emuella_j2k.Mj2Movie(path),
                emuella_j2k.Mj2Movie(str(path)),
                emuella_j2k.Mj2Movie(file),
                emuella_j2k.Mj2Movie(io.BytesIO(path.read_bytes())),
            ]
            self.assertFalse(file.closed)
        for movie in movies:
            self.assertEqual(movie.info, expected.info)
            self.assertEqual(seen(movie.decode(1, 0)), seen(expected.decode(1, 0)))

    def test_a_path_is_closed_and_its_file_may_go(self):
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "film.mj2"
            path.write_bytes(self.data("plain"))
            movie = emuella_j2k.Mj2Movie(path)
            path.unlink()
            self.assertEqual(seen(movie.decode(1, 0)), seen(self.movie("plain").decode(1, 0)))

    def test_failures_to_read(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(emuella_j2k.SourceError) as raised:
                emuella_j2k.Mj2Movie(pathlib.Path(folder) / "none.mj2")
            self.assertIsInstance(raised.exception.__cause__, FileNotFoundError)

        class Broken(io.BytesIO):
            def read(self, *_):
                raise LookupError("a tape broke")

        class Short(io.BytesIO):
            def read(self, *_):
                return b""

        data = self.data("plain")
        with self.assertRaises(emuella_j2k.SourceError) as raised:
            emuella_j2k.Mj2Movie(Broken(data))
        self.assertIsInstance(raised.exception.__cause__, LookupError)
        self.assertRaises(emuella_j2k.SourceError, emuella_j2k.Mj2Movie, Short(data))
        for source in (None, 7, [data]):
            self.assertRaises(TypeError, emuella_j2k.Mj2Movie, source)

    @unittest.skipUnless(sys.maxsize > 1 << 60, "a size of 64 bits")
    def test_storage_for_a_file_is_told_from_a_limit(self):
        class Vast(io.BytesIO):
            def seek(self, *_):
                return 1 << 60

            tell = seek

        with self.assertRaises(emuella_j2k.ResourceLimitError) as raised:
            emuella_j2k.Mj2Movie(Vast(), max_file_bytes=(1 << 60) - 1)
        self.assertIs(type(raised.exception), emuella_j2k.ResourceLimitError)
        with self.assertRaises(emuella_j2k.AllocationFailedError):
            emuella_j2k.Mj2Movie(Vast(), max_file_bytes=1 << 60)


class Ownership(Fixtures):
    def test_answers_outlive_the_movie(self):
        movie = self.movie("described")
        image, data = movie.decode(1, 0), movie.sample_data(2, 0)
        before = seen(image), bytes(data)
        del movie
        self.assertEqual((seen(image), data), before)

    def test_threads_share_a_movie(self):
        movie = self.movie("described")
        count = movie.track(1)["sample_count"]
        expected = [seen(movie.decode(1, index)) for index in range(count)]
        found = [None] * 6

        def decode(worker):
            index = worker % count
            found[worker] = [seen(movie.decode(1, index)) for _ in range(4)]

        threads = [threading.Thread(target=decode, args=(one,)) for one in range(6)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(found, [[expected[one % count]] * 4 for one in range(6)])


class Hostile(Fixtures):
    def use(self, data):
        """Everything that a file gives, each part of which can be refused."""
        try:
            movie = emuella_j2k.Mj2Movie(data)
        except ERRORS:
            return False
        for number in movie.info["tracks"][:4]:
            track = movie.track(number)
            for call in (
                lambda: movie.sample(number, 0),
                lambda: movie.sample_data(number, 0, track["sample_count"] or 0),
                lambda: movie.sample_at(number, 1, 10),
                lambda: movie.decode(number, 0, max_output_samples=1 << 16),
                lambda: movie.decode(
                    number, 0, picture="top_field", mode="rendered", max_output_samples=1 << 16
                ),
            ):
                try:
                    call()
                except ERRORS:
                    pass
        return True

    def test_every_truncation_is_refused(self):
        for name in ("described", "fields"):
            data = self.data(name)
            with self.subTest(file=name):
                for length in range(0, len(data), 3):
                    self.assertFalse(self.use(data[:length]))

    def test_every_changed_byte_has_an_answer(self):
        read = 0
        for name in ("described", "fields", "palette"):
            data = self.data(name)
            with self.subTest(file=name):
                for at in range(0, len(data), 5):
                    for change in (0x01, 0x80, 0xFF):
                        changed = bytearray(data)
                        changed[at] ^= change
                        read += self.use(bytes(changed))
        self.assertGreater(read, 0)

    def test_samples_that_share_their_bytes_do_not_grow_a_file(self):
        """A small file whose table says that each sample is a large one."""
        film = emuella_j2k.Mj2Writer(file := io.BytesIO(), 1)
        film.add_video_track(1, emuella_j2k.FileOptions("grayscale"))
        picture = numpy.zeros((2, 2), numpy.uint8)
        film.encode_frame(1, picture, emuella_j2k.Encoder(), 1)
        film.add_audio_track("offset_binary", 1, 8, 8)
        sound = bytes(range(250)) * 8
        for _ in range(100):
            film.write_audio(2, sound)
        film.finish()
        data = file.getvalue()
        count = emuella_j2k.Mj2Movie(data).track(2)["sample_count"]
        self.assertEqual(count, 100 * len(sound))
        # The table has a place for each call, all of which become the first. The
        # bytes of the other calls go.
        first = emuella_j2k.Mj2Movie(data).sample(2, 0)["offset"]
        table = data.rindex(b"stco") + 12
        places = [data[at : at + 4] for at in range(table, table + 400, 4)]
        self.assertEqual(places[0], first.to_bytes(4, "big"))
        same = data[:table] + places[0] * 100 + data[table + 400 :]
        same = same[: first + len(sound)] + same[same.rindex(b"moov") - 4 :]
        movie = emuella_j2k.Mj2Movie(same)
        self.assertEqual(movie.track(2)["sample_count"], count)
        self.assertEqual(movie.sample_data(2, count - len(sound), len(sound)), sound)
        with self.assertRaises(emuella_j2k.ResourceLimitError) as raised:
            movie.sample_data(2, 0, count)
        self.assertIn("mj2_sample_bytes", str(raised.exception))


if __name__ == "__main__":
    unittest.main()
