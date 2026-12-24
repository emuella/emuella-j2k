"""Writing Motion JPEG 2000 files with the Python binding.

`mj2.json` has the calls that write some of the project-authored files, whose
bytes the facade wrote. The same calls must give the same bytes here.
"""

import io
import json
import os
import pathlib
import stat
import sys
import tempfile
import threading
import unittest

import numpy

import emuella_j2k
from emuella_j2k import Coding, Component, Encoder, FileOptions, Mj2Movie, Mj2Writer

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
GREY = FileOptions("grayscale")


def value(one):
    """What an answer of the manifest was."""
    if isinstance(one, dict) and set(one) == {"bytes"}:
        return bytes.fromhex(one["bytes"])
    if isinstance(one, dict):
        return {key: value(item) for key, item in one.items()}
    if isinstance(one, list):
        return tuple(value(item) for item in one)
    return one


def picture(number=0, size=(8, 6)):
    return numpy.add.outer(numpy.arange(size[1]) * 9, numpy.arange(size[0]) * 5 + number).astype(
        numpy.uint8
    )


def encoder(**options):
    return Encoder(coding=Coding(decomposition_levels=1), **options)


def file_options(described):
    arguments = value(described)
    if "palette" in arguments:
        arguments["palette"] = emuella_j2k.Palette(**arguments["palette"])
    return FileOptions(**arguments)


def call(film, method, arguments):
    """Make a call of the manifest."""
    arguments = value(arguments)
    if method == "encode_frame":
        image, levels = arguments.pop("image"), arguments.pop("levels")
        width, height = image["size"]
        planes = []
        for plane in image["planes"]:
            across, down = plane["separation"]
            samples = numpy.frombuffer(plane["samples"], numpy.uint8)
            samples = samples.reshape(-(-height // down), -(-width // across))
            planes.append(Component(samples, separation=(across, down)))
        arguments.update(image=planes, size=image["size"])
        arguments["encoder"] = Encoder(coding=Coding(decomposition_levels=levels))
    if method == "add_video_track":
        arguments["file"] = file_options(arguments["file"])
    return getattr(film, method)(**arguments)


class Writing(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)
        self.path = self.folder / "film.mj2"

    def names(self):
        return sorted(one.name for one in self.folder.iterdir())

    def film(self, file=None):
        """A file with a track, to which a grey picture can go."""
        film = Mj2Writer(io.BytesIO() if file is None else file, 600)
        film.add_video_track(10, GREY)
        return film

    def refuse(self, message, call, error=emuella_j2k.InvalidArgumentError):
        with self.assertRaises(error) as raised:
            call()
        self.assertIs(type(raised.exception), error)
        self.assertIn(message, str(raised.exception))


class FacadeParity(Writing):
    @classmethod
    def setUpClass(cls):
        if FIXTURES is None:
            raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
        cls.root = pathlib.Path(FIXTURES)
        cls.films = json.loads((cls.root / "mj2.json").read_text(encoding="utf-8"))["films"]

    def test_the_same_calls_write_the_same_bytes(self):
        methods = set()
        for answer in self.films:
            with self.subTest(film=answer["name"]):
                expected = (self.root / f"{answer['name']}.mj2").read_bytes()
                file = io.BytesIO()
                for target in (file, self.path):
                    with Mj2Writer(target, **value(answer["options"])) as film:
                        tracks = 0
                        for method, arguments in answer["steps"]:
                            result = call(film, method, arguments)
                            methods.add(method)
                            if method.startswith("add_"):
                                tracks += 1
                                self.assertEqual(result, tracks)
                            else:
                                self.assertIsNone(result)
                self.assertEqual(file.getvalue(), expected)
                self.assertEqual(self.path.read_bytes(), expected)
                self.assertEqual(self.names(), ["film.mj2"])
        self.assertEqual(len(methods), 6)

    def test_what_reading_gives_writes_the_file_again(self):
        """The descriptions and the arguments have one form."""
        expected = (self.root / "described.mj2").read_bytes()
        steps = next(one for one in self.films if one["name"] == "described")["steps"]
        file = next(arguments["file"] for method, arguments in steps if method == "add_video_track")
        movie = Mj2Movie(expected)
        track = movie.track(1)
        (frames,) = track["descriptions"]
        output = io.BytesIO()
        info = movie.info
        with Mj2Writer(
            output,
            info["timescale"],
            creation_time=info["creation_time"],
            matrix=info["matrix"],
            volume=info["volume"],
        ) as film:
            film.add_video_track(
                track["timescale"],
                file_options(file),
                display_size=(track["width"], track["height"]),
                graphics_mode=track["graphics_mode"],
                **{name: track[name] for name in ("opcolor", "matrix", "layer", "language")},
                **{
                    name: frames[name]
                    for name in ("fields", "original_format", "pixel_aspect_ratio", "clean_aperture")
                },
            )
            film.set_edits(1, track["edits"])
            data = movie.sample_data(1, 0)
            film.write_frame(1, data[data.index(b"\xff\x4f\xff\x51") :], 4004)
        again = Mj2Movie(output.getvalue())
        copy = again.track(1)
        for name in ("edits", "matrix", "width", "height", "layer", "language", "graphics_mode"):
            self.assertEqual(copy[name], track[name])
        self.assertEqual(copy["descriptions"], track["descriptions"])
        self.assertEqual(again.info["matrix"], info["matrix"])


class Frames(Writing):
    def test_encoded_pictures_come_back(self):
        for size in ((1, 1), (8, 6), (33, 17)):
            pictures = [picture(number, size) for number in range(4)]
            file = io.BytesIO()
            with self.film(file) as film:
                for one in pictures:
                    film.encode_frame(1, one, encoder(), 1)
            movie = Mj2Movie(file.getvalue())
            for index, one in enumerate(pictures):
                numpy.testing.assert_array_equal(movie.decode(1, index).planes[0], one)

    def test_a_frame_has_the_bytes_of_encode(self):
        files = io.BytesIO(), io.BytesIO()
        with self.film(files[0]) as film:
            film.encode_frame(1, picture(), encoder(), 3)
        with self.film(files[1]) as film:
            film.write_frame(1, encoder().encode(picture()), 3)
        self.assertEqual(files[0].getvalue(), files[1].getvalue())

    def test_the_arguments_of_encode(self):
        file = io.BytesIO()
        samples = numpy.stack([picture(number).astype(numpy.uint16) for number in range(3)])
        with Mj2Writer(file, 600) as film:
            film.add_video_track(10, FileOptions("srgb"))
            film.encode_frame(1, samples, encoder(), 1, layout="CHW", precision=12)
            film.encode_frame(1, numpy.moveaxis(samples, 0, -1), encoder(), 1, precision=12)
        movie = Mj2Movie(file.getvalue())
        self.assertEqual(movie.sample_data(1, 0), movie.sample_data(1, 1))
        for plane, one in zip(movie.decode(1, 0).planes, samples, strict=True):
            numpy.testing.assert_array_equal(plane, one)

    def test_a_frame_of_two_fields(self):
        files = io.BytesIO(), io.BytesIO()
        whole = picture()
        for file in files:
            film = Mj2Writer(file, 600)
            film.add_video_track(25, GREY, fields="bottom_first")
            if file is files[0]:
                film.encode_frame(1, whole, encoder(), 1)
            else:
                fields = [encoder().encode(whole[first::2].copy()) for first in (1, 0)]
                film.write_frame(1, fields, 1)
            film.finish()
        self.assertEqual(files[0].getvalue(), files[1].getvalue())
        movie = Mj2Movie(files[0].getvalue())
        numpy.testing.assert_array_equal(movie.decode(1, 0).planes[0], whole)
        for name, first in (("top_field", 0), ("first_field", 1), ("second_field", 0)):
            plane = movie.decode(1, 0, picture=name).planes[0]
            numpy.testing.assert_array_equal(plane, whole[first::2])

    def test_a_limit_of_the_encoder_is_kept(self):
        film = self.film()
        call = lambda: film.encode_frame(1, picture(), encoder(max_output_bytes=20), 1)
        self.assertRaises(emuella_j2k.ResourceLimitError, call)

    def test_an_unbounded_array_is_refused_before_it_is_copied(self):
        film = self.film()
        film.add_video_track(10, GREY, fields="top_first")
        bounded = encoder(max_working_bytes=1 << 28)
        for side in (1 << 16, 1 << 30):
            image = numpy.broadcast_to(numpy.uint8(1), (side, side))
            for track in (1, 2):
                with self.subTest(side=side, track=track):
                    call = lambda: film.encode_frame(track, image, bounded, 1)
                    self.assertRaises(emuella_j2k.ResourceLimitError, call)

    def test_the_limits_are_those_of_a_field(self):
        """A frame too large for the encoder, whose fields are not."""
        whole = numpy.zeros((512, 512), numpy.uint8)
        needs = [encoder().requirements(one)["working_bytes"] for one in (whole, whole[:256])]
        film = self.film()
        film.add_video_track(10, GREY, fields="top_first")
        # Coded data comes on top of what is needed.
        bounded = encoder(max_working_bytes=sum(needs) // 2)
        call = lambda: film.encode_frame(1, whole, bounded, 1)
        self.assertRaises(emuella_j2k.ResourceLimitError, call)
        film.encode_frame(2, whole, bounded, 1)

    def test_a_stopped_frame_leaves_the_file_as_it_was(self):
        flag = emuella_j2k.CancelFlag()
        flag.cancel()
        files = io.BytesIO(), io.BytesIO()
        for file in files:
            with self.film(file) as film:
                film.encode_frame(1, picture(), encoder(), 1)
                if file is files[0]:
                    with self.assertRaises(emuella_j2k.CancelledError):
                        film.encode_frame(1, picture(), encoder(), 1, cancel=flag)
                film.encode_frame(1, picture(1), encoder(), 1)
        self.assertEqual(files[0].getvalue(), files[1].getvalue())


class Refusals(Writing):
    def test_a_movie(self):
        self.refuse("timescale", lambda: Mj2Writer(self.path, 0))
        self.assertEqual(self.names(), [])
        self.assertRaises(TypeError, Mj2Writer, None, 600)
        self.assertRaises(TypeError, Mj2Writer, self.path)
        self.assertRaises(ValueError, Mj2Writer, self.path, 600, matrix=(1, 2, 3))
        self.assertRaises(OverflowError, Mj2Writer, self.path, -1)
        self.assertEqual(self.names(), [])

    def test_a_track(self):
        film = self.film()
        xml = [("xml", b"<still/>")]
        aperture = {
            "width": (8, 1),
            "height": (6, 1),
            "horizontal_offset": (0, 1),
            "vertical_offset": (0, 1),
        }
        for message, arguments in (
            ("timescale", {"timescale": 0}),
            ("JP2 file", {"file": FileOptions("grayscale", format="jph")}),
            ("JP2 file", {"file": FileOptions("grayscale", metadata=xml)}),
            ("fields", {"fields": "odd_first"}),
            ("original_format", {"original_format": "top_first"}),
            ("graphics_mode", {"opcolor": (1, 2, 3)}),
            ("clean_aperture", {"clean_aperture": {"width": (8, 1)}}),
            ("clean_aperture", {"clean_aperture": {**aperture, "depth": (1, 1)}}),
            ("language", {"language": "english"}),
            ("language", {"language": "E!!"}),
            ("language", {"language": "été"}),
        ):
            with self.subTest(arguments=arguments):
                arguments = {"timescale": 10, "file": GREY, **arguments}
                self.refuse(message, lambda: film.add_video_track(**arguments))
        self.assertRaises(TypeError, film.add_video_track, 10, "grayscale")
        self.assertRaises(TypeError, film.add_video_track, 10, GREY, clean_aperture=(8, 6))
        self.assertRaises(ValueError, film.add_video_track, 10, GREY, matrix=(1, 2, 3))
        for message, arguments in (
            ("encoding", ("float", 1, 16, 8000)),
            ("", ("offset_binary", 0, 8, 8000)),
            ("", ("offset_binary", 1, 12, 8000)),
            ("", ("offset_binary", 1, 8, 0)),
        ):
            with self.subTest(arguments=arguments):
                with self.assertRaises(emuella_j2k.J2kError) as raised:
                    film.add_audio_track(*arguments)
                self.assertIn(message, str(raised.exception))
        # Nothing of this took a number.
        self.assertEqual(film.add_audio_track("offset_binary", 1, 8, 8000), 2)

    def test_a_frame_or_audio(self):
        film = self.film()
        film.add_audio_track("twos_complement", 2, 16, 8000)
        stream = encoder().encode(picture())
        invalid = emuella_j2k.J2kError
        for call in (
            lambda: film.write_frame(3, stream, 1),
            lambda: film.write_frame(2, stream, 1),
            lambda: film.write_frame(1, [], 1),
            lambda: film.write_frame(1, [stream, stream], 1),
            lambda: film.write_frame(1, stream[:20], 1),
            lambda: film.write_frame(1, b"", 1),
            lambda: film.encode_frame(3, picture(), encoder(), 1),
            lambda: film.encode_frame(2, picture(), encoder(), 1),
            lambda: film.encode_frame(1, numpy.stack([picture()] * 3, -1), encoder(), 1),
            lambda: film.encode_frame(1, picture(), encoder(), 1, layout="WHC"),
            lambda: film.encode_frame(1, [Component(picture())], encoder(), 1, size=(9, 9)),
            lambda: film.write_audio(3, bytes(4)),
            lambda: film.write_audio(1, bytes(4)),
            lambda: film.write_audio(2, bytes(3)),
            lambda: film.write_audio(2, b""),
        ):
            self.assertRaises(invalid, call)
        for call in (
            lambda: film.write_frame(1, None, 1),
            lambda: film.write_frame(1, [stream, None], 1),
            lambda: film.encode_frame(1, "picture", encoder(), 1),
            lambda: film.encode_frame(1, picture(), None, 1),
            lambda: film.write_audio(2, [1, 2]),
        ):
            self.assertRaises(TypeError, call)

    def test_refusals_leave_the_file_as_it_was(self):
        files = io.BytesIO(), io.BytesIO()
        for file in files:
            with self.film(file) as film:
                film.encode_frame(1, picture(), encoder(), 1)
                if file is files[0]:
                    before = file.getvalue()
                    for call in (
                        lambda: film.write_frame(1, b"none", 1),
                        lambda: film.write_audio(1, b"none"),
                        lambda: film.add_video_track(0, GREY),
                        lambda: film.set_edits(9, []),
                    ):
                        self.assertRaises(emuella_j2k.J2kError, call)
                    self.assertEqual(file.getvalue(), before)
                film.encode_frame(1, picture(1), encoder(), 1)
        self.assertEqual(files[0].getvalue(), files[1].getvalue())

    def test_edits(self):
        film = self.film()
        film.encode_frame(1, picture(), encoder(), 1)
        for edits in (
            [{}],
            [{"duration": 1}],
            [{"duration": 1, "content": ("empty",), "rate": 1}],
            [{"duration": 1, "content": ("reverse", 1)}],
        ):
            with self.subTest(edits=edits):
                self.assertRaises(
                    emuella_j2k.InvalidArgumentError, film.set_edits, 1, edits
                )
        for content in ((), ("media",), ("empty", 1), ("dwell", "now"), "empty"):
            with self.subTest(content=content):
                edits = [{"duration": 1, "content": content}]
                self.assertRaises((TypeError, ValueError), film.set_edits, 1, edits)

    def test_a_movie_that_cannot_be_finished_can_be_put_right(self):
        film = self.film(self.path)
        film.encode_frame(1, picture(), encoder(), 1)
        film.set_edits(1, [{"duration": 60, "content": ("media", 10**6)}])
        self.assertRaises(emuella_j2k.InvalidArgumentError, film.finish)
        self.assertFalse(self.path.exists())
        film.set_edits(1, [{"duration": 60, "content": ("media", 0)}])
        film.finish()
        self.assertEqual(Mj2Movie(self.path).info["duration"], 60)

    def test_a_finished_file_takes_no_more(self):
        film = self.film(self.path)
        film.encode_frame(1, picture(), encoder(), 1)
        film.finish()
        written = self.path.read_bytes()
        for call in (
            film.finish,
            lambda: film.add_video_track(10, GREY),
            lambda: film.encode_frame(1, picture(), encoder(), 1),
            lambda: film.write_audio(1, b"1"),
            lambda: film.set_edits(1, []),
        ):
            self.refuse("finished", call)
        film.discard()
        self.assertEqual(self.path.read_bytes(), written)


class Paths(Writing):
    def test_a_file_appears_when_it_is_whole(self):
        film = self.film(self.path)
        film.encode_frame(1, picture(), encoder(), 1)
        self.assertFalse(self.path.exists())
        (temporary,) = self.names()
        self.assertTrue(temporary.startswith("."))
        # What was written is there and not in the process.
        self.assertGreater((self.folder / temporary).stat().st_size, 0)
        film.finish()
        self.assertEqual(self.names(), ["film.mj2"])
        self.assertEqual(Mj2Movie(self.path).track(1)["sample_count"], 1)

    def test_a_file_that_is_there_stays_until_then(self):
        for end in ("finish", "discard", "exception", "delete"):
            with self.subTest(end=end):
                self.path.write_bytes(b"before")
                film = self.film(self.path)
                film.encode_frame(1, picture(), encoder(), 1)
                self.assertEqual(self.path.read_bytes(), b"before")
                if end == "exception":
                    with self.assertRaises(KeyError), film:
                        raise KeyError
                elif end == "delete":
                    del film
                else:
                    getattr(film, end)()
                self.assertEqual(self.names(), ["film.mj2"])
                self.assertEqual(self.path.read_bytes() == b"before", end != "finish")

    def test_a_discarded_file_takes_no_more(self):
        film = self.film(self.path)
        film.discard()
        film.discard()
        self.assertEqual(self.names(), [])
        self.refuse("discarded", film.finish)
        self.refuse("discarded", lambda: film.write_audio(1, b"1"))
        with film:
            pass

    def test_a_block_that_cannot_finish_leaves_nothing(self):
        with self.assertRaises(emuella_j2k.InvalidArgumentError):
            with self.film(self.path) as film:
                film.encode_frame(1, picture(), encoder(), 1)
                film.set_edits(1, [{"duration": 60, "content": ("media", 10**6)}])
        self.assertEqual(self.names(), [])
        self.refuse("discarded", film.finish)

    def test_a_block_may_finish_or_discard_by_itself(self):
        with self.film(self.path) as film:
            film.encode_frame(1, picture(), encoder(), 1)
            film.finish()
        self.assertEqual(self.names(), ["film.mj2"])
        self.path.unlink()
        with self.film(self.path) as film:
            film.discard()
        self.assertEqual(self.names(), [])

    def test_two_writers_beside_each_other(self):
        films = [self.film(self.folder / f"{name}.mj2") for name in "ab"]
        for number, film in enumerate(films):
            film.encode_frame(1, picture(number), encoder(), 1)
        for film in films:
            film.finish()
        self.assertEqual(self.names(), ["a.mj2", "b.mj2"])
        for number, name in enumerate(self.names()):
            plane = Mj2Movie(self.folder / name).decode(1, 0).planes[0]
            numpy.testing.assert_array_equal(plane, picture(number))

    def test_a_path_may_be_relative_to_a_folder_that_changes(self):
        before = os.getcwd()
        self.addCleanup(os.chdir, before)
        os.chdir(self.folder)
        film = self.film("film.mj2")
        film.encode_frame(1, picture(), encoder(), 1)
        os.chdir(before)
        film.finish()
        self.assertEqual(self.names(), ["film.mj2"])

    @unittest.skipUnless(os.name == "posix", "the modes and links of POSIX")
    def test_the_mode_and_the_link_of_a_replaced_file_stay(self):
        self.path.write_bytes(b"before")
        self.path.chmod(0o640)
        link = self.folder / "link.mj2"
        link.symlink_to("film.mj2")
        with self.film(link) as film:
            film.encode_frame(1, picture(), encoder(), 1)
        self.assertTrue(link.is_symlink())
        self.assertEqual(stat.S_IMODE(self.path.stat().st_mode), 0o640)
        self.assertEqual(Mj2Movie(link).track(1)["sample_count"], 1)

    @unittest.skipUnless(os.name == "posix", "the links of POSIX")
    def test_a_link_to_a_file_that_is_not_there_yet(self):
        (self.folder / "reels").mkdir()
        (self.folder / "folder").symlink_to("reels")
        for name, target, file in (
            ("near", "near.mj2", "near.mj2"),
            ("whole", str(self.folder / "whole.mj2"), "whole.mj2"),
            ("inner", "folder/inner.mj2", "reels/inner.mj2"),
            ("second", "near-again", "again.mj2"),
        ):
            with self.subTest(name=name):
                link = self.folder / name
                link.symlink_to(target)
                if name == "second":
                    (self.folder / target).symlink_to("again.mj2")
                film = self.film(link)
                film.encode_frame(1, picture(), encoder(), 1)
                self.assertFalse(link.exists())
                film.finish()
                self.assertTrue(link.is_symlink())
                self.assertFalse((self.folder / file).is_symlink())
                self.assertEqual(Mj2Movie(self.folder / file).track(1)["sample_count"], 1)

    @unittest.skipUnless(os.name == "posix", "the links of POSIX")
    def test_links_that_lead_nowhere(self):
        for name, target in ("a", "b"), ("b", "a"), ("c", "none/film.mj2"):
            (self.folder / name).symlink_to(target)
        for name in "abc":
            with self.subTest(name=name):
                self.assertRaises(OSError, Mj2Writer, self.folder / name, 600)
        self.assertEqual(self.names(), ["a", "b", "c"])

    def test_a_path_that_cannot_have_a_file(self):
        for path in (self.folder, self.folder / "none" / "film.mj2", ""):
            with self.subTest(path=path):
                self.assertRaises(OSError, Mj2Writer, path, 600)
        self.assertEqual(self.names(), [])

    def test_a_place_that_is_taken_meanwhile(self):
        film = self.film(self.path)
        film.encode_frame(1, picture(), encoder(), 1)
        self.path.mkdir()
        self.assertRaises(OSError, film.finish)
        self.assertEqual(self.names(), ["film.mj2"])
        self.refuse("incomplete", film.finish)

    def test_a_device_is_written_directly(self):
        with self.film(os.devnull) as film:
            film.encode_frame(1, picture(), encoder(), 1)
        self.assertTrue(os.path.exists(os.devnull))
        self.assertFalse(os.path.isfile(os.devnull))

    @unittest.skipUnless(os.path.exists("/dev/full"), "a device that is full")
    def test_a_device_that_is_full(self):
        self.assertRaises(OSError, Mj2Writer, "/dev/full", 600)
        self.assertTrue(os.path.exists("/dev/full"))


class FileObjects(Writing):
    def test_a_write_may_take_a_part(self):
        class Slow(io.BytesIO):
            def write(self, data):
                self.calls = getattr(self, "calls", 0) + 1
                return super().write(data[:7])

        files = io.BytesIO(), Slow()
        for file in files:
            with self.film(file) as film:
                film.encode_frame(1, picture(), encoder(), 1)
            self.assertFalse(file.closed)
        self.assertEqual(files[0].getvalue(), files[1].getvalue())
        self.assertGreater(files[1].calls, 10)

    def test_a_file_starts_where_the_object_is(self):
        """The places in the file are from its own first byte."""
        file = io.BytesIO(b"before")
        file.seek(0, io.SEEK_END)
        with self.film(file) as film:
            film.encode_frame(1, picture(), encoder(), 1)
        self.assertEqual(file.getvalue()[:6], b"before")
        numpy.testing.assert_array_equal(
            Mj2Movie(file.getvalue()[6:]).decode(1, 0).planes[0], picture()
        )

    def test_a_large_part_goes_in_pieces(self):
        lengths = []

        class Counted(io.BytesIO):
            def write(self, data):
                lengths.append(len(data))
                return super().write(data)

        samples = bytes(range(256)) * 10_000
        with self.film(file := Counted()) as film:
            film.encode_frame(1, picture(), encoder(), 1)
            film.write_audio(film.add_audio_track("offset_binary", 1, 8, 8000), samples)
        self.assertLessEqual(max(lengths), 1 << 20)
        movie = Mj2Movie(file.getvalue())
        count = movie.track(2)["sample_count"]
        self.assertEqual(movie.sample_data(2, 0, count), samples)

    def test_a_failed_write_ends_the_file(self):
        class Full(io.BytesIO):
            answer = None

            def write(self, data):
                if self.answer is not None:
                    return self.answer()
                return super().write(data)

        def fail():
            raise LookupError("a tape broke")

        for answer, error in (
            (fail, LookupError),
            (lambda: 0, ValueError),
            (lambda: 10**9, ValueError),
            (lambda: -1, TypeError),
            (lambda: "all", TypeError),
        ):
            with self.subTest(error=error):
                film = self.film(file := Full())
                file.answer = answer
                self.assertRaises(error, film.encode_frame, 1, picture(), encoder(), 1)
                file.answer = None
                self.refuse("incomplete", lambda: film.encode_frame(1, picture(), encoder(), 1))
                self.refuse("incomplete", film.finish)
                with self.assertRaises(emuella_j2k.InvalidArgumentError), film:
                    pass
                film.discard()
                self.refuse("discarded", film.finish)

    def test_no_write_gives_no_writer(self):
        class Nothing:
            def write(self, _):
                return None

        self.assertRaises(TypeError, Mj2Writer, Nothing(), 600)
        self.assertRaises(TypeError, Mj2Writer, io.StringIO(), 600)

    def test_a_write_cannot_call_the_writer(self):
        refusals = []

        class Calls(io.BytesIO):
            film = None

            def write(self, data):
                if self.film is not None:
                    for one in (self.film.finish, self.film.discard):
                        try:
                            one()
                        except emuella_j2k.InvalidArgumentError as error:
                            refusals.append(str(error))
                return super().write(data)

        film = self.film(file := Calls())
        file.film = film
        film.encode_frame(1, picture(), encoder(), 1)
        self.assertEqual(refusals, ["another call is writing with this Mj2Writer"] * len(refusals))
        self.assertEqual(len(refusals) % 2, 0)
        self.assertTrue(refusals)
        file.film = None
        film.finish()
        self.assertEqual(Mj2Movie(file.getvalue()).track(1)["sample_count"], 1)

    def test_a_writer_lets_go_of_its_object(self):
        file = io.BytesIO()
        before = sys.getrefcount(file)
        film = self.film(file)
        self.assertGreater(sys.getrefcount(file), before)
        film.discard()
        self.assertEqual(sys.getrefcount(file), before)


class Threads(Writing):
    def test_a_second_thread_is_refused_and_the_file_goes_on(self):
        entered, leave = threading.Event(), threading.Event()

        class Waits(io.BytesIO):
            wait = False

            def write(self, data):
                if self.wait:
                    entered.set()
                    leave.wait(30)
                return super().write(data)

        film = self.film(file := Waits())
        file.wait = True
        arguments = (1, picture(), encoder(), 1)
        thread = threading.Thread(target=film.encode_frame, args=arguments)
        thread.start()
        self.assertTrue(entered.wait(30))
        try:
            self.refuse("another call", lambda: film.encode_frame(*arguments))
            self.refuse("another call", film.finish)
            self.refuse("another call", film.discard)
        finally:
            leave.set()
            thread.join()
        film.finish()
        self.assertEqual(Mj2Movie(file.getvalue()).track(1)["sample_count"], 1)

    def test_threads_take_turns(self):
        """Every frame that was taken is there, and no other."""
        film = self.film(self.path)
        taken = []

        def write(number):
            for _ in range(20):
                try:
                    film.encode_frame(1, picture(number), encoder(), 1)
                except emuella_j2k.InvalidArgumentError:
                    continue
                taken.append(number)

        threads = [threading.Thread(target=write, args=(one,)) for one in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        film.finish()
        movie = Mj2Movie(self.path)
        found = [int(movie.decode(1, one).planes[0][0, 0]) for one in range(len(taken))]
        self.assertEqual(sorted(found), sorted(taken))
        self.assertEqual(movie.track(1)["sample_count"], len(taken))


if __name__ == "__main__":
    unittest.main()
