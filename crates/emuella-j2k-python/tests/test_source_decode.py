"""The Python binding's `SourceDecoder` against the facade's, and its reads.

The manifest that `test_general_decode.py` describes has, as `source`, the
answers of the facade's `SourceDecoder` to each request of a raw codestream.
Arrays need numpy; the reads, failures and refusals do not.
"""

import gc
import io
import os
import pathlib
import re
import tempfile
import threading
import unittest
import weakref

import emuella_j2k
import test_general_decode as general

numpy = general.numpy

SIDE = 128
TILE = 32
# The samples of one tile, which has no numpy array without numpy.
IMAGE = memoryview(
    bytes((x * 7 + y * 3 + (x * y) % 11) % 256 for y in range(SIDE) for x in range(SIDE))
).cast("B", shape=[SIDE, SIDE])


def tiled():
    """A codestream of sixteen tiles."""
    return emuella_j2k.Encoder(tile_size=(TILE, TILE)).encode(IMAGE)


class File(io.BytesIO):
    """A file object that records its reads and may do something in each."""

    def __init__(self, data, action=None):
        super().__init__(data)
        self.reads = []
        self.action = action

    def read(self, size=-1):
        if self.action is not None:
            self.action()
        offset = self.tell()
        data = super().read(size)
        self.reads.append((offset, len(data)))
        return data


class ShortReads(io.BytesIO):
    """A file object whose reads return a few bytes, as those of a socket do."""

    def read(self, size=-1):
        return bytearray(super().read(min(size, 7)))


class FacadeParity(unittest.TestCase):
    """A path and a file object answer as the facade's `SourceDecoder` does."""

    opener = emuella_j2k.SourceDecoder

    @classmethod
    def setUpClass(cls):
        cls.root, cls.manifest = general.load_manifest()
        cls.cases = [
            (fixture, index, cls.arguments(case["request"]), case["source"])
            for fixture in cls.manifest["fixtures"]
            if cls.opens(fixture)
            for index, case in enumerate(fixture["cases"])
            if "source" in case
        ]

    @staticmethod
    def opens(fixture):
        return fixture["info"]["container"] is None

    @staticmethod
    def arguments(request):
        kwargs = general.request_kwargs(request)
        assert kwargs.pop("mode") == "components"
        return kwargs

    def sources(self, fixture):
        """Each way to give a file, as `(kind, source)`."""
        path = self.root / fixture["file"]
        data = path.read_bytes()
        return (
            ("path", path),
            ("name", str(path)),
            ("memory", io.BytesIO(data)),
            ("short", ShortReads(data)),
        )

    def compare(self, name, check):
        """Check each request of each source against the facade's answer to `name`."""
        for fixture, index, kwargs, source in self.cases:
            for kind, opened in self.sources(fixture):
                with self.subTest(fixture=fixture["name"], case=index, source=kind):
                    check(type(self).opener(opened), kwargs, source[name])

    def assert_refusal(self, expected, call):
        with self.assertRaises(getattr(emuella_j2k, expected["exception"])) as raised:
            call()
        if expected["feature"] is not None:
            self.assertEqual(raised.exception.feature, expected["feature"])

    def test_describe(self):
        def check(decoder, kwargs, expected):
            if "error" in expected:
                self.assert_refusal(expected["error"], lambda: decoder.describe(**kwargs))
            else:
                self.assertEqual(decoder.describe(**kwargs), expected)

        self.compare("describe", check)

    def test_decode_refusals(self):
        refused = []

        def check(decoder, kwargs, expected):
            if "error" in expected:
                refused.append(expected)
                self.assert_refusal(expected["error"], lambda: decoder.decode(**kwargs))

        self.compare("decode", check)
        self.assertTrue(refused)

    @unittest.skipIf(numpy is None, "numpy is not installed")
    def test_decode_arrays(self):
        compared = []

        def check(decoder, kwargs, expected):
            if "error" in expected:
                return
            compared.append(expected)
            image = decoder.decode(**kwargs)
            self.assertIsInstance(image, emuella_j2k.DecodedImage)
            self.assertEqual((image.width, image.height), (expected["width"], expected["height"]))
            self.assertEqual(image.color_model, expected["color_model"])
            self.assertEqual(image.components, expected["components"])
            self.assertEqual(
                [plane.tolist() for plane in image.planes],
                general.expected_planes(self.root, expected),
            )

        self.compare("decode", check)
        self.assertTrue(compared)


@unittest.skipIf(numpy is None, "numpy is not installed")
class Reads(unittest.TestCase):
    """Requests read what they need, from any thread."""

    @classmethod
    def setUpClass(cls):
        cls.data = tiled()
        cls.samples = numpy.asarray(IMAGE)

    def test_a_tile_reads_its_own_packets(self):
        file = File(self.data)
        decoder = emuella_j2k.SourceDecoder(file)
        opened = sum(length for _, length in file.reads)
        self.assertLess(opened, len(self.data) // 2)
        for x, y in ((0, 0), (3, 2), (3, 2)):
            with self.subTest(tile=(x, y)):
                file.reads.clear()
                decoder.describe(tile=(x, y))
                self.assertEqual(file.reads, [])
                (plane,) = decoder.decode(tile=(x, y)).planes
                rows, columns = (slice(at * TILE, (at + 1) * TILE) for at in (y, x))
                numpy.testing.assert_array_equal(plane, self.samples[rows, columns])
                self.assertLess(sum(length for _, length in file.reads), len(self.data) // 8)
        file.reads.clear()
        (plane,) = decoder.decode().planes
        numpy.testing.assert_array_equal(plane, self.samples)
        # The headers are not read again.
        self.assertLess(sum(length for _, length in file.reads), len(self.data))

    def test_threads_share_a_file_object(self):
        # The object's position is one, so a seek between the seek and read of
        # another thread would give wrong samples.
        decoder = emuella_j2k.SourceDecoder(ShortReads(self.data))
        failures = []

        def run(first):
            for index in range(first, first + 16):
                y, x = divmod(index % 16, 4)
                (plane,) = decoder.decode(tile=(x, y), max_threads=1 + index % 3).planes
                rows, columns = (slice(at * TILE, (at + 1) * TILE) for at in (y, x))
                if not numpy.array_equal(plane, self.samples[rows, columns]):
                    failures.append((x, y))

        threads = [threading.Thread(target=run, args=(first,)) for first in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(failures, [])

    def test_retained_storage(self):
        decoder = emuella_j2k.SourceDecoder(io.BytesIO(self.data))
        decoder.decode()
        self.assertGreater(decoder.retained_bytes, 0)
        decoder.release_retained()
        self.assertEqual(decoder.retained_bytes, 0)
        numpy.testing.assert_array_equal(decoder.decode().planes[0], self.samples)

    def test_open_files(self):
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory, "image.j2k")
            path.write_bytes(self.data)
            for buffering in (0, -1):
                with self.subTest(buffering=buffering), open(path, "rb", buffering) as file:
                    (plane,) = emuella_j2k.SourceDecoder(file).decode().planes
                    numpy.testing.assert_array_equal(plane, self.samples)


class Failures(unittest.TestCase):
    """What a source does wrong reaches the caller."""

    @classmethod
    def setUpClass(cls):
        cls.data = tiled()

    def failing(self, error, data=None):
        """An open decoder whose file object raises `error` from now on."""

        def fail():
            if armed:
                raise error

        armed = []
        file = File(data or self.data, fail)
        decoder = emuella_j2k.SourceDecoder(file)
        armed.append(True)
        return decoder, armed

    def test_a_read_that_raises(self):
        cause = OSError("the disc is gone")
        decoder, armed = self.failing(cause)
        for threads in (None, 1, 4):
            with self.subTest(threads=threads):
                with self.assertRaisesRegex(emuella_j2k.SourceError, "the disc is gone") as raised:
                    decoder.decode(max_threads=threads)
                self.assertIs(raised.exception.__cause__, cause)
        armed.clear()
        if numpy is not None:
            self.assertEqual(decoder.decode().planes[0].tolist(), IMAGE.tolist())

    def test_a_cause_belongs_to_its_request(self):
        # Every thread of a request may fail before the request ends.
        data = emuella_j2k.Encoder(tile_size=(8, 8)).encode(IMAGE)
        made = []

        class Gone(OSError):
            """One that a weak reference can follow."""

        def fail(message, request):
            error = Gone(message)
            error.request = request
            made.append(weakref.ref(error))
            raise error

        for name, message in (("equal", "gone"), ("distinct", None), ("marked", "a\0007")):
            current = None

            def action():
                if current is not None:
                    fail(message or f"read {len(made)}", current)

            decoder = emuella_j2k.SourceDecoder(File(data, action))
            for request in range(6):
                with self.subTest(messages=name, request=request):
                    current = request
                    with self.assertRaises(emuella_j2k.SourceError) as raised:
                        decoder.decode(max_threads=64)
                    cause = raised.exception.__cause__
                    self.assertEqual(cause.request, request)
                    self.assertRegex(str(raised.exception), f"Gone: {re.escape(str(cause))}\\)$")
            # None is kept once its request has ended.
            del raised, cause
            gc.collect()
            self.assertEqual([error for error in made if error() is not None], [])

    def test_an_interrupt_is_not_a_source_error(self):
        decoder, _ = self.failing(KeyboardInterrupt())
        with self.assertRaises(KeyboardInterrupt):
            decoder.decode()

    def test_opening_fails(self):
        class Unseekable(io.BytesIO):
            def seek(self, *_):
                raise io.UnsupportedOperation("seek")

        class NoLength(io.BytesIO):
            def tell(self):
                return None

        with tempfile.TemporaryDirectory() as directory:
            for source, cause in (
                (os.path.join(directory, "missing.j2k"), FileNotFoundError),
                (Unseekable(self.data), io.UnsupportedOperation),
                (NoLength(self.data), TypeError),
                (io.StringIO("text"), TypeError),
            ):
                with self.subTest(cause=cause.__name__):
                    with self.assertRaises(emuella_j2k.SourceError) as raised:
                        emuella_j2k.SourceDecoder(source)
                    self.assertIsInstance(raised.exception.__cause__, cause)
            with self.assertRaises(emuella_j2k.SourceError):
                emuella_j2k.SourceDecoder(directory)
        closed = io.BytesIO(self.data)
        closed.close()
        with self.assertRaises(emuella_j2k.SourceError) as raised:
            emuella_j2k.SourceDecoder(closed)
        self.assertIsInstance(raised.exception.__cause__, ValueError)

    def test_reads_that_return_something_else(self):
        for value, pattern in (
            (None, "not NoneType"),
            ("text", "not str"),
            (bytes(1 << 20), "returned 1048576 bytes"),
        ):

            class Wrong(io.BytesIO):
                def read(self, size=-1):
                    return value

            with self.subTest(pattern=pattern):
                with self.assertRaisesRegex(emuella_j2k.SourceError, pattern) as raised:
                    emuella_j2k.SourceDecoder(Wrong(self.data))
                self.assertIsInstance(raised.exception.__cause__, TypeError)

    def test_a_source_that_shrinks(self):
        file = io.BytesIO(self.data)
        decoder = emuella_j2k.SourceDecoder(file)
        file.truncate(len(self.data) // 2)
        with self.assertRaisesRegex(emuella_j2k.SourceError, "ended early") as raised:
            decoder.decode()
        self.assertIsNone(raised.exception.__cause__)

    def test_a_read_that_uses_the_decoder(self):
        decoder = None

        def decode():
            if decoder is not None:
                decoder.decode()

        for threads in (None, 1, 4):
            with self.subTest(threads=threads):
                decoder = None
                decoder = emuella_j2k.SourceDecoder(File(self.data, decode))
                with self.assertRaisesRegex(emuella_j2k.SourceError, "cannot use the decoder"):
                    decoder.decode(max_threads=threads)

    def test_cancellation(self):
        flag = emuella_j2k.CancelFlag()
        decoder = emuella_j2k.SourceDecoder(io.BytesIO(self.data))
        flag.cancel()
        with self.assertRaises(emuella_j2k.CancelledError):
            decoder.decode(cancel=flag)
        # The first read of a request sets the flag that stops it.
        flag = emuella_j2k.CancelFlag()
        file = File(self.data)
        decoder = emuella_j2k.SourceDecoder(file)
        file.action = flag.cancel
        file.reads.clear()
        with self.assertRaises(emuella_j2k.CancelledError):
            decoder.decode(cancel=flag, max_threads=1)
        self.assertLess(len(file.reads), 16)
        with self.assertRaises(TypeError):
            decoder.decode(cancel=True)

    def test_files_are_for_the_other_decoder(self):
        grey = emuella_j2k.wrap_codestream(self.data, emuella_j2k.FileOptions("grayscale"))
        with self.assertRaisesRegex(emuella_j2k.UnsupportedError, "SourceFileDecoder") as raised:
            emuella_j2k.SourceDecoder(io.BytesIO(grey))
        self.assertEqual(raised.exception.feature, "input_format")

    def test_damaged_codestreams(self):
        # The facade says of a source that ends too soon that its read failed.
        for data, exception in (
            (b"", emuella_j2k.SourceError),
            (self.data[:1], emuella_j2k.SourceError),
            (self.data[:60], emuella_j2k.SourceError),
            (self.data[:-9], emuella_j2k.SourceError),
            (bytes(100), emuella_j2k.InvalidInputError),
            (self.data[:4] + bytes(100), emuella_j2k.InvalidInputError),
        ):
            with self.subTest(length=len(data)):
                with self.assertRaises(exception):
                    emuella_j2k.SourceDecoder(io.BytesIO(data))

    def test_damaged_packets(self):
        # The packets of the last tile, which opening does not read.
        damaged = self.data[:-200] + b"\xff\xff" * 99 + self.data[-2:]
        decoder = emuella_j2k.SourceDecoder(io.BytesIO(damaged))
        with self.assertRaises(emuella_j2k.InvalidInputError):
            decoder.decode(tile=(3, 3))

    def test_limits(self):
        for limits in ({"max_header_bytes": 10}, {"max_markers": 2}, {"max_tile_parts": 15}):
            with self.subTest(**limits):
                with self.assertRaisesRegex(emuella_j2k.UnsupportedError, "limit"):
                    emuella_j2k.SourceDecoder(io.BytesIO(self.data), **limits)
        decoder = emuella_j2k.SourceDecoder(
            io.BytesIO(self.data), max_header_bytes=4096, max_markers=99, max_tile_parts=16
        )
        with self.assertRaises(emuella_j2k.ResourceLimitError):
            decoder.decode(max_output_samples=1)

    def test_arguments(self):
        for source in (None, 7, self.data, object()):
            with self.subTest(source=type(source).__name__):
                with self.assertRaises(TypeError):
                    emuella_j2k.SourceDecoder(source)
        decoder = emuella_j2k.SourceDecoder(io.BytesIO(self.data))
        for kwargs in (
            {"component_domain": "native"},
            {"max_quality_layers": 0},
            {"max_threads": 0},
            {"region": (0, 0, 0, 1)},
            {"components": [9]},
            {"tile": (4, 0)},
        ):
            with self.subTest(**{key: str(value) for key, value in kwargs.items()}):
                with self.assertRaises(emuella_j2k.InvalidArgumentError):
                    decoder.decode(**kwargs)
                with self.assertRaises(emuella_j2k.InvalidArgumentError):
                    decoder.describe(**kwargs)
        for call in (
            lambda: decoder.decode(mode="components"),
            lambda: decoder.describe(cancel=emuella_j2k.CancelFlag()),
            lambda: decoder.decode((0, 0, 1, 1)),
        ):
            with self.assertRaises(TypeError):
                call()


if __name__ == "__main__":
    unittest.main()
