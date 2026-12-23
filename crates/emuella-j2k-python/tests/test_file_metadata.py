"""Reading the metadata boxes of a file with the Python binding.

The boxes are written by the binding's own `FileOptions`, whose bytes
`test_general_encode.py` compares with the facade's, or made here. Nothing
needs numpy.
"""

import struct
import unittest
import uuid

import emuella_j2k

ID = uuid.UUID("f81d4fae-7dec-11d0-a765-00a0c91e6bf6")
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


if __name__ == "__main__":
    unittest.main()
