"""Reading the metadata boxes of a file with the Python binding.

The boxes are written by the binding's own `FileOptions`, whose bytes
`test_general_encode.py` compares with the facade's, or made here. Nothing
needs numpy.
"""

import io
import pathlib
import struct
import tempfile
import unittest
import uuid

import emuella_j2k

ID = uuid.UUID(bytes=b"project-metadata")
METADATA = [
    ("xml", b"<title>An example</title>"),
    ("uuid", ID.bytes, b"\x00\x01\xff"),
    ("uuid_info", [ID.bytes, bytes(range(16))], "https://example.com/%C3%A9"),
    ("intellectual_property", b"\x00rights"),
    ("xml", b"<second/>"),
]


def codestream():
    samples = memoryview(bytes(range(64))).cast("B", shape=[8, 8])
    return emuella_j2k.Encoder().encode(samples)


def file(metadata=(), **options):
    options = emuella_j2k.FileOptions("grayscale", metadata=list(metadata), **options)
    return emuella_j2k.wrap_codestream(codestream(), options)


def box(kind, contents):
    return struct.pack(">I4s", 8 + len(contents), kind) + contents


def in_header(data, added):
    """Add boxes at the end of the JP2 Header box."""
    start = data.index(b"jp2h") - 4
    (length,) = struct.unpack_from(">I", data, start)
    header = data[start + 8 : start + length] + added
    return data[:start] + box(b"jp2h", header) + data[start + length :]


class Metadata(unittest.TestCase):
    def test_boxes_read_as_they_were_written(self):
        for file_format in ("jp2", "jph"):
            with self.subTest(format=file_format):
                if file_format == "jph":
                    encoder = emuella_j2k.Encoder(
                        coding=emuella_j2k.Coding(block_coder="high_throughput")
                    )
                    samples = memoryview(bytes(64)).cast("B", shape=[8, 8])
                    data = encoder.encode_file(
                        samples,
                        emuella_j2k.FileOptions("grayscale", format="jph", metadata=METADATA),
                    )
                else:
                    data = file(METADATA)
                found = emuella_j2k.read_file_metadata(data)
                self.assertEqual({item["place"] for item in found}, {"file"})
                self.assertCountEqual([item["box"] for item in found], METADATA)
                # What was read describes the same file.
                self.assertEqual(
                    emuella_j2k.read_file_metadata(file([item["box"] for item in found])), found
                )

    def test_a_file_without_metadata(self):
        self.assertEqual(emuella_j2k.read_file_metadata(file()), [])

    def test_boxes_of_the_jp2_header(self):
        data = in_header(file([("xml", b"<file/>")]), box(b"xml ", b"<header/>"))
        self.assertEqual(
            emuella_j2k.read_file_metadata(data),
            [
                {"place": "jp2_header", "box": ("xml", b"<header/>")},
                {"place": "file", "box": ("xml", b"<file/>")},
            ],
        )

    def test_a_damaged_codestream_does_not_matter(self):
        data = file(METADATA)
        start = data.index(b"jp2c") + 4
        damaged = data[:start] + bytes(len(codestream())) + data[start + len(codestream()) :]
        self.assertEqual(
            emuella_j2k.read_file_metadata(damaged), emuella_j2k.read_file_metadata(data)
        )

    def test_refusals(self):
        with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
            emuella_j2k.read_file_metadata(codestream())
        self.assertEqual(raised.exception.feature, "input_format")
        data = file(METADATA)
        for damaged in (
            b"",
            data[:20],
            data.replace(b"\x0d\x0a\x87\x0a", b"\x0d\x0a\x87\x0b", 1),
            # The list promises more identifiers than its box holds.
            file() + box(b"uinf", box(b"ulst", struct.pack(">H", 9) + ID.bytes)),
            file() + box(b"uuid", ID.bytes[:8]),
        ):
            with self.subTest(length=len(damaged)):
                with self.assertRaises(emuella_j2k.InvalidInputError):
                    emuella_j2k.read_file_metadata(damaged)
        with self.assertRaises(TypeError):
            emuella_j2k.read_file_metadata("text")
        with self.assertRaises(TypeError):
            emuella_j2k.read_file_metadata(data, 5)

    def test_limits(self):
        data = file(METADATA)
        found = emuella_j2k.read_file_metadata(data)
        for limits in ({"max_boxes": 1}, {"max_bytes": 1}):
            with self.subTest(**limits):
                with self.assertRaises(emuella_j2k.ResourceLimitError):
                    emuella_j2k.read_file_metadata(data, **limits)
        self.assertEqual(
            emuella_j2k.read_file_metadata(data, max_boxes=1000, max_bytes=len(data)), found
        )


class Reads(io.BytesIO):
    """A file object that adds up what is read from it."""

    total = 0

    def read(self, size=-1):
        data = super().read(size)
        self.total += len(data)
        return data


class IccProfiles(unittest.TestCase):
    """A profile is what the file has, whatever its bytes are."""

    READERS = (
        emuella_j2k.read_file_icc_profiles,
        lambda data, **limits: emuella_j2k.read_source_file_icc_profiles(
            io.BytesIO(data), **limits
        ),
    )

    def test_profiles_of_every_box(self):
        self.assertEqual([read(file()) for read in self.READERS], [[], []])
        added = [
            box(b"colr", method + b"\0\0" + profile)
            for method, profile in ((b"\x02", b"nonsense"), (b"\x05", b"no"), (b"\x03", b""))
        ]
        data = in_header(file(METADATA), b"".join(added))
        expected = [
            {"specification": 1, "method": "restricted_icc", "profile": b"nonsense"},
            {"specification": 3, "method": "any_icc", "profile": b""},
        ]
        for read in self.READERS:
            self.assertEqual(read(data), expected)
            # Neither the codestream nor any other box is judged.
            start = data.index(b"jp2c") + 4
            self.assertEqual(read(data[:start] + bytes(len(data) - start)), expected)

    def test_refusals(self):
        data = in_header(file(), box(b"colr", b"\x02\0\0" + bytes(100)))
        for read in self.READERS:
            with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
                read(codestream())
            self.assertEqual(raised.exception.feature, "input_format")
            for damaged in (b"", data[:20], data[:100], in_header(file(), box(b"colr", b"\x02"))):
                with self.subTest(length=len(damaged)):
                    with self.assertRaises(emuella_j2k.InvalidInputError):
                        read(damaged)
            for limits in ({"max_boxes": 0}, {"max_bytes": 102}):
                with self.subTest(**limits):
                    with self.assertRaises(emuella_j2k.ResourceLimitError):
                        read(data, **limits)
            self.assertEqual(len(read(data, max_boxes=1000, max_bytes=len(data))), 1)
            with self.assertRaises(TypeError):
                read(data, 5)

    def test_what_a_source_reads(self):
        data = in_header(file(METADATA), box(b"colr", b"\x03\0\0profile"))
        data += box(b"free", bytes(1 << 16)) + box(b"jp2c", bytes(1 << 16))
        source = Reads(data)
        (found,) = emuella_j2k.read_source_file_icc_profiles(source)
        self.assertEqual(found["profile"], b"profile")
        self.assertLess(source.total, 1000)
        with self.assertRaises(emuella_j2k.SourceError):
            emuella_j2k.read_source_file_icc_profiles("/nonexistent/image.jp2")


class SourceMetadata(unittest.TestCase):
    """`read_source_file_metadata` answers as `read_file_metadata` does."""

    def test_paths_and_file_objects(self):
        data = in_header(file(METADATA), box(b"xml ", b"<header/>"))
        found = emuella_j2k.read_file_metadata(data)
        self.assertEqual(len(found), len(METADATA) + 1)
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory, "image.jp2")
            path.write_bytes(data)
            for source in (path, str(path), io.BytesIO(data)):
                with self.subTest(source=type(source).__name__):
                    self.assertEqual(emuella_j2k.read_source_file_metadata(source), found)
            with open(path, "rb") as opened:
                self.assertEqual(emuella_j2k.read_source_file_metadata(opened), found)

    def test_the_codestream_is_passed_over(self):
        # A codestream and a free box that end the file, both of them long.
        data = file(METADATA)
        data += box(b"free", bytes(1 << 16)) + box(b"jp2c", bytes(1 << 16))
        source = Reads(data)
        self.assertEqual(
            emuella_j2k.read_source_file_metadata(source), emuella_j2k.read_file_metadata(data)
        )
        self.assertLess(source.total, 1000)

    def test_refusals(self):
        data = file(METADATA)
        read = emuella_j2k.read_source_file_metadata
        with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
            read(io.BytesIO(codestream()))
        self.assertEqual(raised.exception.feature, "input_format")
        for damaged in (b"", data[:20], data[:-3], file() + box(b"uuid", ID.bytes[:8])):
            with self.subTest(length=len(damaged)):
                with self.assertRaises(emuella_j2k.InvalidInputError):
                    read(io.BytesIO(damaged))
        for limits in ({"max_boxes": 1}, {"max_bytes": 1}):
            with self.subTest(**limits):
                source = Reads(data)
                with self.assertRaises(emuella_j2k.ResourceLimitError):
                    read(source, **limits)
                # No contents are read.
                self.assertLess(source.total, 32)
        # The boxes in the header and the brands count too, returned or not.
        brands = data[:12] + box(b"ftyp", b"jp2 \0\0\0\0" + b"jp2 " * 65_536) + data[32:]
        for many in (in_header(data, box(b"free", b"") * 65_536), brands):
            emuella_j2k.read_file_metadata(many)
            for reader in (read, emuella_j2k.SourceFileDecoder):
                with self.assertRaises(emuella_j2k.ResourceLimitError):
                    reader(io.BytesIO(many))
        with self.assertRaises(emuella_j2k.SourceError) as raised:
            read("/nonexistent/image.jp2")
        self.assertIsInstance(raised.exception.__cause__, FileNotFoundError)
        for source in (data, None):
            with self.assertRaises(TypeError):
                read(source)

    def test_a_read_that_raises(self):
        class Gone(io.BytesIO):
            def read(self, size=-1):
                raise cause

        cause = OSError("the disc is gone")
        with self.assertRaisesRegex(emuella_j2k.SourceError, "the disc is gone") as raised:
            emuella_j2k.read_source_file_metadata(Gone(file()))
        self.assertIs(raised.exception.__cause__, cause)


if __name__ == "__main__":
    unittest.main()
