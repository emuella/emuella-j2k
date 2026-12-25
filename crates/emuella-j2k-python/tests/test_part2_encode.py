"""Encoding with the extensions of ISO/IEC 15444-2 from Python.

`python_binding_fixtures` of the test support describes project-authored encodes
in Python's words, in `part2_encoding.json`, with the Rust facade's answer to
each. The native tests of the C interface have the same encodes.
"""

import io
import json
import os
import pathlib
import sys
import threading
import unittest

import numpy

import emuella_j2k
from emuella_j2k import (
    ComponentCollection,
    Decomposition,
    Encoder,
    GammaTransform,
    IrreversibleKernel,
    Part2,
    Part2Component,
    ReversibleKernel,
    TableTransform,
)
from test_general_decode import expected_planes
from test_general_encode import Case, grey

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")

DTYPES = {
    "unsigned_8": "u1",
    "signed_16": "i2",
    "signed_32": "i4",
    "float_32": "f4",
    "float_64": "f8",
}


def numbers(given):
    """A kind and its values, of which JSON has some as strings."""
    kind, values = given
    return kind, [float(one) if isinstance(one, str) else one for one in values]


def packed(kind, values, order="="):
    """The same numbers as an array."""
    return numpy.array(values, dtype=DTYPES[kind]).astype(order + DTYPES[kind])


class Part2Case(Case):
    """A case whose encoder has extensions, with its numbers as lists or arrays."""

    def __init__(self, root, case, arrays=False):
        super().__init__(root, case)
        self.arrays = arrays

    def numbers(self, given, shape=None):
        if given is None:
            return None
        kind, values = numbers(given)
        if not self.arrays:
            return kind, values
        items = packed(kind, values, ">")
        if shape is not None and len(values) == shape[0] * shape[1]:
            # As the columns of another array, so not in one piece.
            items = items.reshape(shape).T.copy().T
        return items

    def collection(self, given):
        shape = (len(given["outputs"]), len(given["inputs"]))
        return ComponentCollection(
            given["inputs"],
            given["outputs"],
            self.numbers(given["array"], shape),
            offsets=self.numbers(given["offsets"]),
        )

    def component(self, given):
        point = given["point_transform"]
        if isinstance(point, dict):
            [(kind, own)] = point.items()
            point = {"gamma": GammaTransform, "table": TableTransform}[kind](**own)
        decomposition = given["decomposition"]
        if decomposition is not None:
            decomposition = Decomposition(
                decomposition["splits"], decomposition["depths"], decomposition["structure"]
            )
        kernel = given["kernel"]
        if kernel is not None:
            [(kind, own)] = kernel.items()
            if kind == "reversible":
                kernel = ReversibleKernel(list(map(tuple, own["steps"])), starts_odd=own["starts_odd"])
            else:
                steps = [[float(one) for one in step] for step in own["steps"]]
                kernel = IrreversibleKernel(
                    steps, scale=float(own["scale"]), starts_odd=own["starts_odd"]
                )
        return Part2Component(
            point_transform=point,
            deadzone=given["deadzone"],
            trellis=given["trellis"],
            decomposition=decomposition,
            kernel=kernel,
        )

    def part2(self):
        given = self.case["encoder"]["part2"]
        return Part2(
            bypass_start=given["bypass_start"],
            dc_offsets=self.numbers(given["dc_offsets"]),
            components=[self.component(one) for one in given["components"]],
            component_stages=[
                [self.collection(one) for one in stage] for stage in given["component_stages"]
            ],
        )

    def encoder(self, **changes):
        arguments = self.arguments(self.case["encoder"])
        arguments["coding"] = self.coding(self.case["encoder"]["coding"])
        arguments["part2"] = self.part2()
        return Encoder(**{**arguments, **changes})


class Answers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not FIXTURES:
            raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
        cls.root = pathlib.Path(FIXTURES)
        cls.answers = json.loads((cls.root / "part2_encoding.json").read_text(encoding="utf-8"))

    def encoded(self):
        for case in self.answers["encoded"]:
            with self.subTest(case=case["name"]):
                yield case, (self.root / case["result"]["file"]).read_bytes()

    def named(self, name):
        [case] = [one for one in self.answers["encoded"] if one["name"] == name]
        return Part2Case(self.root, case)

    def assert_refused(self, expected, call):
        refusal = expected["error"]
        with self.assertRaises(emuella_j2k.J2kError) as raised:
            call()
        self.assertIs(type(raised.exception), getattr(emuella_j2k, refusal["exception"]))
        self.assertEqual(str(raised.exception), refusal["message"])


class FacadeParity(Answers):
    def test_bytes_and_what_an_encode_needs(self):
        self.assertGreater(len(self.answers["encoded"]), 25)
        for case, bytes in self.encoded():
            for arrays in (False, True):
                own = Part2Case(self.root, case, arrays)
                self.assertTrue(own.run() == bytes)
                self.assertEqual(own.requirements(), case["requirements"])
                depths = own.encoder().component_depths(own.image(case["image"]))
                self.assertEqual(depths, case["depths"])

    def test_the_image_is_read_back(self):
        for case, bytes in self.encoded():
            expected = expected_planes(self.root, case["decode"])
            planes = emuella_j2k.Decoder(bytes).decode(mode="components").planes
            self.assertEqual([plane.tolist() for plane in planes], expected)

    def test_a_part_is_rendered_as_it_is_in_the_whole(self):
        parts = 0
        for _, bytes in self.encoded():
            decoder = emuella_j2k.Decoder(bytes)
            try:
                whole = decoder.decode(mode="rendered")
            except emuella_j2k.UnsupportedError as error:
                with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
                    decoder.decode(mode="rendered", region=(1, 2, 3, 2))
                self.assertEqual(str(raised.exception), str(error))
                continue
            part = decoder.decode(mode="rendered", region=(1, 2, 3, 2))
            for whole, part in zip(whole.planes, part.planes, strict=True):
                self.assertEqual(part.tolist(), whole[2:4, 1:4].tolist())
            parts += 1
        self.assertGreater(parts, 20)

    def test_every_refusal_of_the_facade(self):
        self.assertGreater(len(self.answers["refused"]), 50)
        for case in self.answers["refused"]:
            with self.subTest(case=case["name"]):
                self.assertIn(case["says"], case["result"]["error"]["message"])
                for arrays in (False, True):
                    own = Part2Case(self.root, case, arrays)
                    self.assert_refused(case["result"], own.run)

    def test_gains_of_sub_bands(self):
        asked = 0
        for case in self.answers["encoded"] + self.answers["refused"]:
            for own in case["encoder"]["part2"]["components"]:
                given = own["decomposition"]
                if given is None:
                    continue
                asked += 1
                made = Decomposition(given["splits"], given["depths"], given["structure"])
                if given["sub_band_gains"] is not None:
                    self.assertEqual(made.sub_band_gains, given["sub_band_gains"])
                    continue
                with self.assertRaisesRegex(
                    emuella_j2k.InvalidArgumentError, "`decomposition`.*an encode refuses"
                ):
                    made.sub_band_gains
        self.assertGreater(asked, 10)

    def test_codestreams_in_a_jpx_file(self):
        for case, bytes in self.encoded():
            formats = [
                {
                    "precision": one["precision"],
                    "signed": one["component"]["format"] in "bh",
                }
                for one in case["image"]
            ]
            alike = all(one == formats[0] for one in formats)
            width, height = self.answers["size"]
            image = {"width": width, "height": height, "components": len(formats)}
            image["sample_format"] = formats[0] if alike else None
            header = {"image_header": image, "component_formats": None if alike else formats}
            layer = {}
            if len(formats) == 2:
                layer["channel_definitions"] = [
                    {"channel": 0, "kind": 0, "association": 1},
                    {"channel": 1, "kind": 1, "association": 0},
                ]
            color = {"method": "enumerated", "space": 17 if len(formats) < 3 else 16}
            contents = emuella_j2k.JpxContents(
                [bytes], color, default_codestream_header=header, default_layer_header=layer
            )
            written = emuella_j2k.write_jpx(contents)
            self.assertTrue(written == (self.root / case["jpx"]["file"]).read_bytes())
            file = emuella_j2k.JpxFile(written)
            self.assertEqual(file.departures, [])
            self.assertEqual(file.read_codestream(0), bytes)

    def test_decorrelations(self):
        self.assertTrue(self.answers["decorrelations"])
        for one in self.answers["decorrelations"]:
            with self.subTest(case=one["case"], kept=one["kept"]):
                own = self.named(one["case"])
                image = own.image(own.case["image"])
                components, kept = one["components"], one["kept"]
                found = own.encoder().decorrelation(image, components, kept)
                self.assertEqual(found["array"].shape, (len(components), kept))
                self.assertEqual(numpy.asarray(found["array"]).ravel().tolist(), one["array"])
                self.assertEqual(found["offsets"].tolist(), one["offsets"])
                self.assertEqual(found["variances"], one["variances"])


class Encoding(Answers):
    def test_a_decorrelation_goes_into_a_stage(self):
        ramp = numpy.arange(48 * 40).reshape(40, 48) % 251
        image = numpy.stack([ramp, 250 - ramp, ramp // 2 + 60], axis=2).astype("u1")
        found = Encoder().decorrelation(image, [0, 1, 2], 2)
        self.assertLess(found["variances"][1], found["variances"][0])
        stage = [ComponentCollection([0, 1], [0, 1, 2], found["array"], found["offsets"])]
        part2 = Part2(component_stages=[stage])
        depths = Encoder(part2=part2).component_depths(image)
        self.assertEqual(len(depths), 2)
        # The exponents follow the depths, so that the steps are alike.
        components = [
            emuella_j2k.Component(image[..., index].copy(), quantization=(depth + 5, 0))
            for index, depth in enumerate([*depths, 0])
        ]
        codestream = Encoder(part2=part2).encode(components)
        planes = emuella_j2k.Decoder(codestream).decode(mode="components").planes
        for index, plane in enumerate(planes):
            difference = plane.astype("i4") - image[..., index]
            self.assertLessEqual(abs(difference).max(), 2)

    def test_without_extensions_nothing_changes(self):
        plain = Encoder().encode(grey())
        for part2 in (None, Part2(), Part2(components=[Part2Component()])):
            self.assertEqual(Encoder(part2=part2).encode(grey()), plain)

    def test_other_files_refuse_them(self):
        part2 = Part2(components=[Part2Component(point_transform="sign_magnitude")])
        encoder = Encoder(part2=part2)
        image = numpy.zeros((8, 8), "i1")
        self.assertTrue(encoder.encode(image))
        with self.assertRaisesRegex(emuella_j2k.InvalidArgumentError, "`part2`"):
            encoder.encode_file(image, emuella_j2k.FileOptions("grayscale"))
        with self.assertRaisesRegex(emuella_j2k.InvalidArgumentError, "`part2`"):
            with emuella_j2k.Mj2Writer(io.BytesIO(), 600) as film:
                film.add_video_track(10, emuella_j2k.FileOptions("grayscale"))
                film.encode_frame(1, image, encoder, 1)

    def test_threads_share_an_encoder(self):
        own = self.named("together-staged")
        encoder, image = own.encoder(), own.image(own.case["image"])
        expected = (self.root / own.case["result"]["file"]).read_bytes()
        results = [None] * 4

        def encode(slot):
            results[slot] = encoder.encode(image)

        threads = [threading.Thread(target=encode, args=(slot,)) for slot in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(results, [expected] * 4)

    def test_what_was_given_can_change_afterwards(self):
        weights = numpy.eye(3, dtype="f4")
        offsets = [128.0] * 3
        outputs = [0, 1, 2]
        collection = ComponentCollection([0, 1, 2], outputs, weights, ("float_32", offsets))
        stage = [collection]
        part2 = Part2(component_stages=[stage])
        image = numpy.arange(192, dtype="u1").reshape(8, 8, 3)
        encoder = Encoder(quantization=(12, 0), part2=part2)
        before = encoder.encode(image)
        weights[:] = 0
        offsets.clear()
        outputs.clear()
        stage.clear()
        self.assertEqual(encoder.encode(image), before)

    def test_limits_and_cancellation(self):
        image = numpy.zeros((8, 8, 2), "u1")
        cancel = emuella_j2k.CancelFlag()
        cancel.cancel()
        with self.assertRaises(emuella_j2k.CancelledError):
            Encoder().decorrelation(image, [0, 1], 1, cancel=cancel)
        with self.assertRaises(emuella_j2k.ResourceLimitError):
            Encoder(max_working_bytes=1).decorrelation(image, [0, 1], 1)
        for components, kept in ([[], 1], [[0, 0], 1], [[0, 2], 1], [[0, 1], 0], [[0, 1], 3]):
            with self.subTest(components=components, kept=kept):
                with self.assertRaises(emuella_j2k.InvalidArgumentError):
                    Encoder().decorrelation(image, components, kept)
        # An item wider than its sample, whose spare bytes are not zero.
        wide = numpy.full((8, 8, 2), 1 << 16, "u4")
        with self.assertRaises(emuella_j2k.SampleRangeError):
            Encoder().decorrelation(wide, [0, 1], 1, precision=8)


class Endless(list):
    """A list that says that it is short and is not."""

    def __iter__(self):
        while True:
            yield self[0]


class Vast(list):
    """A list that says that it is longer than any."""

    def __len__(self):
        return (1 << 63) - 1


class Refusals(unittest.TestCase):
    def refused(self, message, call, *arguments, error=emuella_j2k.InvalidArgumentError, **named):
        with self.subTest(message=message, arguments=repr(arguments)[:80]):
            with self.assertRaises(error) as raised:
                call(*arguments, **named)
            self.assertIs(type(raised.exception), error)
            # The name of an argument of another type is in a note, which
            # exceptions have from Python 3.11.
            if error is TypeError and message[0] == "'" and sys.version_info < (3, 11):
                return
            notes = getattr(raised.exception, "__notes__", [])
            self.assertIn(message, " ".join([str(raised.exception), *notes]))

    def offsets(self, message, given, **more):
        self.refused(message, Part2, dc_offsets=given, **more)

    def array(self, message, given, **more):
        self.refused(message, ComponentCollection, [0, 1], [0], given, **more)

    def test_numbers_that_their_type_does_not_have(self):
        for kind, below, above in [
            ("unsigned_8", -1, 256),
            ("signed_16", -(1 << 15) - 1, 1 << 15),
        ]:
            for one in (below, above, 1 << 80, -(1 << 80)):
                self.offsets(f"`dc_offsets`: {one} does not fit", (kind, [0, one]))
        for one in (-(1 << 31) - 1, 1 << 31):
            self.array(f"`array`: {one} does not fit in 32 bits", ("signed_32", [one, 0]))
        for one in (1e39, -1e300, 1 << 200):
            self.array("`array`", ("float_32", [one, 0]))
            self.assertTrue(ComponentCollection([0], [0], ("float_64", [one])))
        self.array("is beyond the numbers with 32 bits", ("float_32", [3.5e38, 0]))
        self.array("beyond those with 64 bits", ("float_64", [1 << 2000, 0]))
        # The nearest number with 32 bits stands for one that they cannot hold.
        self.assertTrue(ComponentCollection([0], [0], ("float_32", [0.1])))

    def test_numbers_that_are_none(self):
        for kind in ("signed_16", "signed_32"):
            for one in (0.5, 1.0, "1", None):
                self.array("`array`: a whole number", (kind, [one, 1]), error=TypeError)
        for kind in ("float_32", "float_64"):
            for one in ("1", None, 1j):
                self.array("`array`: a number", (kind, [one, 1]), error=TypeError)
        self.offsets("`dc_offsets` is a kind and its values", [1, 2], error=TypeError)
        self.offsets("`dc_offsets` is a list", ("signed_16", 5), error=TypeError)
        self.offsets("`dc_offsets`: a kind and its values", (3, [1]), error=TypeError)

    def test_kinds_that_a_place_does_not_have(self):
        self.offsets("'signed_32' is not one of 'unsigned_8', 'signed_16'", ("signed_32", [1]))
        self.array("'unsigned_8' is not one of 'signed_16', 'signed_32'", ("unsigned_8", [1, 1]))
        self.array("'float' is not one of", ("float", [1, 1]))
        for kind, one in [("signed_32", "dc_offsets"), ("unsigned_8", "array")]:
            given = numpy.zeros(2, DTYPES[kind])
            (self.offsets if one == "dc_offsets" else self.array)("not one of", given)
        for kind in ("i8", "u2", "f2", "c8", "?"):
            self.array("which is not one of signed_16", numpy.zeros(2, kind))

    def test_arrays_of_another_shape(self):
        self.array("it has the shape [2, 1], and not (1, 2)", numpy.zeros((2, 1), "f4"))
        self.array("and not (1, 2)", numpy.zeros((1, 1, 2), "f4"))
        self.array("and not (1, 2)", numpy.float32(1))
        self.offsets("one dimension", numpy.zeros((1, 1), "f4"))
        # One with too many numbers is not copied.
        wide = numpy.broadcast_to(numpy.float32(0), (1 << 40,))
        self.array("more than 4194304 entries", wide)

    def test_lists_without_an_end(self):
        most = "more than 4194304 entries"
        self.offsets(most, ("signed_16", Endless([1])))
        self.array(most, ("float_64", Endless([1.0])))
        self.refused(most, ComponentCollection, Endless([0]), [0])
        self.refused(most, Decomposition, Endless(["both"]))
        self.refused(most, TableTransform, 8, Endless([0]), 8)
        self.refused("more than 64 entries", ReversibleKernel, Endless([(0, 0, [1])]))
        self.refused(most, IrreversibleKernel, [Endless([0.5])], scale=1.0)
        self.refused("more than 16384", Part2, components=Endless([Part2Component()]))
        one = ComponentCollection([0], [0])
        self.refused(most, Part2, component_stages=[Endless([one])])
        self.refused(most, Part2, component_stages=[[one] * (1 << 21)] * 3)
        self.refused(most, Part2, component_stages=Endless([[]]))
        # What a list says of its length is not believed.
        self.assertEqual(Decomposition(Vast(["both"])).sub_band_gains, [0, 1, 1, 2])
        file = emuella_j2k.JpxContents(
            Vast([Encoder().encode(grey())]), {"method": "enumerated", "space": 17}
        )
        self.assertTrue(emuella_j2k.write_jpx(file))

    def test_values_of_another_type(self):
        self.refused("'bypass_start'", Part2, bypass_start="2", error=TypeError)
        for start in (-2, 0, 1, 5):
            self.refused(f"`bypass_start`: {start} is not 2, 3 or 4", Part2, bypass_start=start)
        self.refused("`components`", Part2, components=[None], error=TypeError)
        self.refused("`component_stages`", Part2, component_stages=[[1]], error=TypeError)
        self.refused("`component_stages`", Part2, component_stages=[1], error=TypeError)
        named = Part2Component
        self.refused("'sign_magnitude'", named, point_transform="gamma")
        self.refused("'point_transform'", named, point_transform=3, error=TypeError)
        self.refused("'kernel'", named, kernel="reversible", error=TypeError)
        self.refused("'decomposition'", named, decomposition=["both"], error=TypeError)
        self.refused("'trellis'", named, trellis=1, error=TypeError)
        self.refused("`deadzone`", named, deadzone=0.5, error=TypeError)
        self.refused("`deadzone`: 32768 does not fit in 16", named, deadzone=1 << 15)
        self.refused("`deadzone`: -32769 does not fit", named, deadzone=[0, -(1 << 15) - 1])
        self.refused("`splits`: 'up' is not one of", Decomposition, ["up"])
        self.refused("`splits`: a split", Decomposition, [2], error=TypeError)
        self.refused("`depths`: 256 does not fit in 8", Decomposition, ["both"], [256])
        self.refused("`values`: -1 does not fit in 32", TableTransform, 8, [0, -1], 8)
        self.refused("`steps`", ReversibleKernel, [(1, 2)], error=ValueError)
        self.refused("`steps`: 256 does not fit in 8", ReversibleKernel, [(256, 0, [1])])
        self.refused("`steps`: 32768 does not fit", ReversibleKernel, [(1, 1 << 15, [1])])
        self.refused("`steps`: 32768 does not fit", ReversibleKernel, [(1, 0, [1 << 15])])
        self.refused("`steps`: a number", IrreversibleKernel, [["1"]], scale=1.0, error=TypeError)
        self.refused("`scale`: a number", IrreversibleKernel, [[1.0]], scale="1", error=TypeError)
        self.refused("`inputs`: 65536 does not fit", ComponentCollection, [1 << 16], [0])
        self.refused("`outputs`: -1 does not fit", ComponentCollection, [0], [-1])
        self.refused("'part2'", Encoder, part2={"bypass_start": 2}, error=TypeError)


class CodePoints(unittest.TestCase):
    """The colour of a JPH file by the code points of Rec. ITU-T H.273."""

    def setUp(self):
        coding = emuella_j2k.Coding(block_coder="high_throughput")
        self.encoder = Encoder(coding=coding)
        self.image = numpy.arange(192, dtype="u1").reshape(8, 8, 3)

    def encode(self, *points, format="jph"):
        file = emuella_j2k.FileOptions(("parameterized", points), format=format)
        return self.encoder.encode_file(self.image, file)

    def test_they_are_written(self):
        for primaries, transfer, matrix, full_range in ((9, 14, 9, False), (12, 8, 1, True)):
            file = self.encode(primaries, transfer, matrix, full_range)
            numbers = b"".join(one.to_bytes(2, "big") for one in (primaries, transfer, matrix))
            box = b"colr\x05\x00\x00" + numbers + bytes([full_range << 7])
            start = file.index(b"colr") - 4
            self.assertEqual(file[start : start + 4], (4 + len(box)).to_bytes(4, "big"))
            self.assertEqual(file[start + 4 :][: len(box)], box)
            planes = emuella_j2k.Decoder(file).decode(mode="components").planes
            self.assertTrue((numpy.dstack(planes) == self.image).all())

    def test_they_are_rendered(self):
        decoded = emuella_j2k.Decoder(self.encode(9, 14, 9, False)).decode()
        self.assertEqual(decoded.color_model, "rgb")

    def test_refusals(self):
        with self.assertRaisesRegex(emuella_j2k.InvalidArgumentError, "JPH file"):
            self.encode(9, 14, 9, False, format="jp2")
        with self.assertRaises(emuella_j2k.InvalidArgumentError):
            self.encode(3, 14, 9, False)
        with self.assertRaisesRegex(emuella_j2k.InvalidArgumentError, "'parameterized'"):
            emuella_j2k.FileOptions(("code_points", (9, 14, 9, False)))
        for points in ((9, 14, 9), (9, 14, 9, 0), (1 << 16, 14, 9, False), (-1, 14, 9, False)):
            with self.subTest(points=points):
                with self.assertRaises((TypeError, OverflowError, ValueError)):
                    emuella_j2k.FileOptions(("parameterized", points))


if __name__ == "__main__":
    unittest.main()
