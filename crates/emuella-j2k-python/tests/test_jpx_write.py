"""Writing JPX files with the Python binding.

`python_binding_fixtures` of the test support writes project-authored files with
the Rust facade. These tests describe the same files, by hand and from what
reading them gives, and must have the same bytes.
"""

import os
import pathlib
import threading
import unittest

import emuella_j2k
from emuella_j2k import JpxContents, JpxFile, write_jpx

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
RGB = {"method": "enumerated", "space": 16}
GREY = {"method": "enumerated", "space": 17}
ID = b"project-metadata"


def instruction_sets(file, sets, **place):
    """Sets as `JpxContents` takes them, from the counts that reading gives."""
    return [
        {**one, "instructions": file.instructions(index, **place)}
        for index, one in enumerate(sets)
    ]


def composition(file):
    one = file.info["composition"]
    return one and {
        **one,
        "instruction_sets": instruction_sets(file, one["instruction_sets"]),
    }


def extensions(file):
    """The extensions of a file whose repeated headers say nothing."""
    found = []
    for number, one in enumerate(file.info["extensions"]):
        groups = [
            {
                "layer_headers": [{}] * (group["layer_headers"][1] - group["layer_headers"][0]),
                "instruction_sets": instruction_sets(
                    file, group["instruction_sets"], extension=number, group=index
                ),
            }
            for index, group in enumerate(one["groups"])
        ]
        found.append(
            {
                "repetitions": one["repetitions"],
                "codestream_headers": [{}] * one["codestream_headers"],
                "groups": groups,
                "frames": one["frames"],
                "start": one["start"],
            }
        )
    return found


def sources(file):
    """The codestreams of a file, in the pieces that it has them in."""

    def source(index):
        data, fragments = file.read_codestream(index), file.codestream(index)["fragments"]
        if fragments is None:
            return data
        return data, [one["length"] for one in fragments]

    return [source(index) for index in range(file.info["codestreams"])]


class Writing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if FIXTURES is None:
            raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
        cls.root = pathlib.Path(FIXTURES)
        cls.stream = JpxFile(cls.data("still")).read_codestream(0)
        cls.grey, _ = sources(JpxFile(cls.data("pieces")))[0]

    @classmethod
    def data(cls, name):
        return (cls.root / f"{name}.jpx").read_bytes()

    def assert_same(self, name, contents):
        written = write_jpx(contents)
        self.assertIsInstance(written, bytes)
        self.assertEqual(written, self.data(name))

    def refused(self, message, *arguments, error=emuella_j2k.InvalidArgumentError, **contents):
        """A refusal, by `JpxContents` or by `write_jpx`, whose message has `message`."""
        with self.assertRaises(error) as raised:
            write_jpx(JpxContents(*(arguments or ([self.stream], RGB)), **contents))
        self.assertIs(type(raised.exception), error)
        self.assertIn(message, str(raised.exception))


class FacadeParity(Writing):
    def test_a_still_picture(self):
        metadata = [{"place": ("file",), "type": b"xml ", "box": ("contents", b"<still/>")}]
        self.assert_same(
            "still", JpxContents([self.stream], RGB, metadata=metadata, baseline=True)
        )
        # The colour can also be in the header that it stands for.
        header = {"color_specifications": [RGB]}
        contents = JpxContents(
            (self.stream,), default_layer_header=header, metadata=metadata, baseline=True
        )
        self.assert_same("still", contents)

    def test_pieces_in_another_order(self):
        file = JpxFile(self.data("pieces"))
        contents = JpxContents(sources(file), GREY, piece_order=[(0, 1), (0, 0)])
        self.assert_same("pieces", contents)

    def test_layers_of_every_kind(self):
        file = JpxFile(self.data("described"))
        info = file.info
        layers = [file.layer(index) for index in range(info["layer_count"])]
        headers = []
        for index in range(info["codestreams"]):
            header = file.codestream(index)
            # The file leaves these out, and the library makes them.
            del header["image_header"], header["component_formats"]
            headers.append(header)
        features = [(one["id"], True) for one in info["requirements"]["vendor"]]
        contents = JpxContents(
            sources(file),
            GREY,
            layer_headers=layers,
            codestream_headers=headers,
            vendor_features=features,
        )
        self.assert_same("described", contents)

    def test_an_animation_with_metadata(self):
        file = JpxFile(self.data("presented"))
        contents = JpxContents(
            sources(file),
            GREY,
            codestream_headers=[{}] * 4,
            layer_headers=[{}] * 4,
            composition=composition(file),
            extensions=extensions(file),
            metadata=file.metadata(),
        )
        self.assert_same("presented", contents)

    def test_component_stages_have_the_formats_that_are_stated(self):
        file = JpxFile(self.data("stages"))
        header = file.codestream(0)
        contents = JpxContents(sources(file), RGB, default_codestream_header=header)
        self.assert_same("stages", contents)
        self.refused("states what they are", sources(file), RGB)

    def test_the_text_of_an_encoder_is_read_back(self):
        samples = memoryview(bytes(range(12))).cast("B", (3, 4))
        streams = [
            emuella_j2k.Encoder(coding=emuella_j2k.Coding(block_coder=coder)).encode(samples)
            for coder in ("classic", "high_throughput")
        ]
        file = JpxFile(write_jpx(JpxContents(streams, GREY)))
        self.assertEqual(file.departures, [])
        self.assertEqual(file.info["layer_count"], 2)
        for index, stream in enumerate(streams):
            self.assertEqual(file.read_codestream(index), stream)
            self.assertEqual(file.decode_layer(index).planes[0].tobytes(), samples.tobytes())


class Contents(Writing):
    def test_groups_of_codestreams(self):
        whole, pieces = self.grey, (self.grey, [40, len(self.grey) - 40])
        registration = {
            "grid": (1, 1),
            "codestreams": [{"codestream": 0, "resolution": (1, 1), "offset": (0, 0)}],
        }
        contents = JpxContents(
            [whole],
            GREY,
            codestream_groups=[[[whole, pieces], [[pieces]]], [whole]],
            piece_order=[(3, 1), (2, 0), (3, 0), (2, 1)],
            layer_headers=[{"registration": registration}],
        )
        file = JpxFile(write_jpx(contents))
        self.assertEqual(file.departures, [])
        info = file.info
        self.assertEqual((info["codestreams"], info["top_level_codestreams"]), (5, 1))
        for index in range(5):
            self.assertEqual(file.read_codestream(index), self.grey)
            fragments = file.codestream(index)["fragments"]
            expected = [40, len(self.grey) - 40] if index in (2, 3) else None
            self.assertEqual(fragments and [one["length"] for one in fragments], expected)
        # In the order that was asked for.
        places = [
            file.codestream(codestream)["fragments"][piece]["offset"]
            for codestream, piece in ((3, 1), (2, 0), (3, 0), (2, 1))
        ]
        self.assertEqual(places, sorted(places))

    def test_an_animation_repeats_and_waits(self):
        shown = {"instructions": [{"life": 5, "next_use": 1}, {"life": None}]}
        for repeats, expected in ((None, None), (3, 3)):
            one = {"width": 3, "height": 3, "repeats": repeats, "instruction_sets": [shown]}
            contents = JpxContents([self.grey] * 2, GREY, composition=one)
            found = JpxFile(write_jpx(contents)).info["composition"]
            self.assertEqual(found["repeats"], expected)
        del one["repeats"]
        file = JpxFile(write_jpx(JpxContents([self.grey] * 2, GREY, composition=one)))
        self.assertEqual(file.info["composition"]["repeats"], 0)
        first, second = file.instructions(0)
        self.assertEqual((first["life"], first["next_use"]), (5, 1))
        self.assertIsNone(second["life"])
        self.assertEqual([frame.duration for frame in file.compose()], [5, None])

    def test_what_was_given_can_change_afterwards(self):
        header = {"color_specifications": [dict(GREY)]}
        streams, order = [(self.grey, [40, len(self.grey) - 40])], [(0, 1), (0, 0)]
        metadata = [{"place": ("file",), "type": b"xml ", "box": ("contents", b"<a/>")}]
        contents = JpxContents(
            streams, default_layer_header=header, piece_order=order, metadata=metadata
        )
        before = write_jpx(contents)
        # Bytes that can change are copied.
        array = bytearray(self.grey)
        copied, whole = JpxContents([array], GREY), JpxContents([self.grey], GREY)
        array[:] = bytes(len(array))
        self.assertEqual(write_jpx(copied), write_jpx(whole))
        header["color_specifications"][0]["space"] = 16
        streams[0][1][0] = 1
        for one in (streams, order, metadata, header):
            one.clear()
        self.assertEqual(write_jpx(contents), before)

    def test_threads_write_the_same_contents(self):
        file = JpxFile(self.data("presented"))
        contents = JpxContents(
            sources(file),
            GREY,
            codestream_headers=[{}] * 4,
            layer_headers=[{}] * 4,
            composition=composition(file),
            extensions=extensions(file),
            metadata=file.metadata(),
        )
        found, start = [None] * 4, threading.Barrier(4)

        def write(index):
            start.wait()
            found[index] = [write_jpx(contents) for _ in range(3)]

        threads = [threading.Thread(target=write, args=(index,)) for index in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(found, [[self.data("presented")] * 3] * 4)


class Refusals(Writing):
    def test_keys_and_names_that_mean_nothing(self):
        streams = [self.grey, self.grey]
        shown = {"instructions": [{"life": 1}]}
        canvas = {"width": 3, "height": 3}
        box = {"place": ("file",), "type": b"xml ", "box": ("contents", b"<a/>")}
        cases = [
            ("a colour has no 'colour'", {"color": {**GREY, "colour": 1}}),
            ("it needs 'space'", {"color": {"method": "enumerated"}}),
            ("has no 'profile'", {"color": {**GREY, "profile": b"abc"}}),
            ("'icc' is not one of", {"color": {"method": "icc"}}),
            ("has no 'colours'", {"default_layer_header": {"colours": []}}),
            ("has the colour already", {"default_layer_header": {"color_specifications": [RGB]}}),
            ("'alpha' is not one of", {"layer_headers": [{"opacity": {"kind": "alpha"}}] * 2}),
            (
                "only a chroma key",
                {"layer_headers": [{"opacity": {"kind": "last_channel", "values": b"a"}}] * 2},
            ),
            (
                "it needs 'values'",
                {"layer_headers": [{"opacity": {"kind": "chroma_key", "channels": 1}}] * 2},
            ),
            (
                "only a fixed-point",
                {
                    "default_layer_header": {
                        "color_specifications": [GREY],
                        "pixel_formats": [{"channel": 0, "format": "integer", "bits": 1}],
                    },
                    "color": None,
                },
            ),
            ("has no 'size'", {"codestream_headers": [{"size": 1}] * 2}),
            ("it needs 'values'", {"codestream_headers": [{"palette": {"entries": 1}}] * 2}),
            ("it needs 'width'", {"composition": {"height": 3}}),
            ("has no 'loops'", {"composition": {**canvas, "loops": 3}}),
            (
                "an instruction has no 'duration'",
                {
                    "composition": {
                        **canvas,
                        "instruction_sets": [{"instructions": [{"duration": 1}]}],
                    }
                },
            ),
            (
                "the standard reserves",
                {"composition": {**canvas, "instruction_sets": [{**shown, "reserved": b"a"}]}},
            ),
            (
                "an instruction set has an instruction at least",
                {"composition": {**canvas, "instruction_sets": [{"instructions": []}]}},
            ),
            ("it needs 'repetitions'", {"extensions": [{}]}),
            ("a group has no 'layers'", {"extensions": [{"groups": [{"layers": 1}]}]}),
            ("a box type has 4 bytes", {"metadata": [{**box, "type": b"xml"}]}),
            ("there is no box 'text'", {"metadata": [{**box, "box": ("text", "a")}]}),
            ("1 values follow 'label'", {"metadata": [{**box, "box": ("label",)}]}),
            ("begins with its name", {"metadata": [{**box, "place": ()}]}),
            ("there is no place 'here'", {"metadata": [{**box, "place": ("here",)}]}),
            ("0 values follow 'file'", {"metadata": [{**box, "place": ("file", 1)}]}),
            (
                "there is no entity 'picture'",
                {"metadata": [{**box, "box": ("number_list", [("picture", 1)])}]},
            ),
        ]
        for message, contents in cases:
            with self.subTest(message=message):
                color = contents.pop("color", GREY)
                self.refused(message, streams, color, **contents)

    def test_values_of_another_type(self):
        streams = [self.grey]
        cases = [
            ("a colour is a dictionary", (streams, "sRGB"), {}),
            ("a codestream", (["codestream"], GREY), {}),
            ("a codestream", ([[self.grey]], GREY), {}),
            ("it is a list", (self.grey, GREY), {}),
            ("a length", ([(self.grey, [1.5])], GREY), {}),
            ("a key", (streams, {1: 2}), {}),
            ("it is a list", (streams, GREY), {"metadata": {}}),
            ("a metadata box is a dictionary", (streams, GREY), {"metadata": [b""]}),
            ("a feature", (streams, GREY), {"vendor_features": [ID]}),
            ("a piece", (streams, GREY), {"piece_order": [1]}),
        ]
        for message, arguments, contents in cases:
            with self.subTest(message=message):
                self.refused(message, *arguments, error=TypeError, **contents)
        with self.assertRaises(TypeError):
            write_jpx(self.grey)
        with self.assertRaises(OverflowError):
            JpxContents(streams, {**GREY, "precedence": 200})
        with self.assertRaises(AttributeError):
            JpxContents(streams, GREY).baseline = True

    def test_lists_without_an_end(self):
        groups = []
        groups.append(groups)
        self.refused(
            "groups are at most 32 deep", [self.grey], GREY, codestream_groups=groups
        )
        # More than there can be at once, though the list itself is short.
        wide = [self.grey] * 1000
        for _ in range(3):
            wide = [wide] * 100
        self.refused(
            "at most 1048576 entries together", [self.grey], GREY, codestream_groups=wide
        )
        self.refused(
            "at most 1048576 entries together",
            [self.grey],
            GREY,
            stated_features=[1] * (1 << 20),
        )

    def test_the_facade_refuses_the_rest(self):
        box = {"place": ("file",), "type": b"jp2c", "box": ("contents", b"")}
        self.refused("codestream", [], GREY)
        self.refused("", [self.grey[:40]], GREY, error=emuella_j2k.InvalidInputError)
        self.refused(
            "APPROX", [self.grey], {**GREY, "approximation": 0}, error=emuella_j2k.InvalidInputError
        )
        self.refused("metadata", metadata=[box])
        self.refused("metadata", metadata=[{**box, "type": b"xml ", "parent": 4}])
        self.refused("piece_order", piece_order=[(0, 1)])
        # 32 groups in one another are the most that there can be.
        for depth, written in ((32, True), (33, False)):
            group = [self.grey]
            for _ in range(depth - 1):
                group = [group]
            header = {"registration": {"grid": (1, 1), "codestreams": []}}
            header["registration"]["codestreams"].append(
                {"codestream": 0, "resolution": (1, 1), "offset": (0, 0)}
            )
            contents = {"codestream_groups": [group], "layer_headers": [header]}
            if written:
                write_jpx(JpxContents([self.grey], GREY, **contents))
            else:
                self.refused("32 deep", [self.grey], GREY, **contents)


if __name__ == "__main__":
    unittest.main()
