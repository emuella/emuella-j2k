"""The Python binding's general decode against the Rust facade's answers.

`EMUELLA_PYTHON_FIXTURES` names a directory written by the
`python_binding_fixtures` example of `emuella-j2k-test-support`: synthetic
inputs, a `manifest.json` of the facade's inspection, descriptions and
refusals, and `.planes` files of the facade's packed planes.
"""

import io
import json
import os
import pathlib
import threading
import unittest

import numpy

import emuella_j2k

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
EXCEPTIONS = (
    "InvalidArgumentError",
    "InvalidInputError",
    "UnsupportedError",
    "SourceError",
    "ResourceLimitError",
    "AllocationFailedError",
    "InternalError",
)


def load_manifest():
    if not FIXTURES:
        raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
    root = pathlib.Path(FIXTURES)
    return root, json.loads((root / "manifest.json").read_text(encoding="utf-8"))


def request_kwargs(request):
    """The request as `Decoder` keyword arguments, omitting the defaults."""
    kwargs = {"mode": request["mode"], "component_domain": request["component_domain"]}
    if request["region"] is not None:
        kwargs["region"] = tuple(request["region"])
    if request["tile"] is not None:
        kwargs["tile"] = tuple(request["tile"])
    if request["reduce"]:
        kwargs["reduce"] = request["reduce"]
    for name in ("components", "max_quality_layers", "max_threads"):
        if request[name] is not None:
            kwargs[name] = request[name]
    return kwargs | icc_kwargs(request)


def icc_kwargs(request):
    """The options for ICC profiles, which few requests have."""
    names = ("any_icc_profile", "icc_black_point_compensation")
    return {name: request[name] for name in names if request.get(name) is not None}


def expected_planes(root, result):
    """Split the facade's packed planes into rows of Python integers.

    Each sample takes the whole bytes its precision needs, in the byte order
    the facade reports; signed samples are sign-extended from that width.
    """
    packed = (root / result["planes"]).read_bytes()
    offset = 0
    planes = []
    for component, order in zip(result["components"], result["byte_orders"]):
        size = (component["precision"] + 7) // 8
        width, height = component["width"], component["height"]
        rows = []
        for _ in range(height):
            row = []
            for _ in range(width):
                row.append(
                    int.from_bytes(
                        packed[offset : offset + size], order, signed=component["signed"]
                    )
                )
                offset += size
            rows.append(row)
        planes.append(rows)
    if offset != len(packed):
        raise AssertionError(f"{result['planes']}: {len(packed) - offset} unread bytes")
    return planes


class FacadeParity(unittest.TestCase):
    """Every fixture request answers as the facade does."""

    @classmethod
    def setUpClass(cls):
        cls.root, cls.manifest = load_manifest()

    def decoder(self, fixture):
        return emuella_j2k.Decoder((self.root / fixture["file"]).read_bytes())

    def assert_refusal(self, expected, call):
        exception = getattr(emuella_j2k, expected["exception"])
        with self.assertRaises(exception) as raised:
            call()
        self.assertIs(type(raised.exception), exception)
        if expected["feature"] is not None:
            self.assertEqual(raised.exception.feature, expected["feature"])

    def test_manifest_covers_every_mode_and_outcome(self):
        cases = [case for fixture in self.manifest["fixtures"] for case in fixture["cases"]]
        modes = {case["request"]["mode"] for case in cases if "error" not in case["decode"]}
        self.assertEqual(modes, {"components", "rendered"})
        formats = {fixture["info"]["format"] for fixture in self.manifest["fixtures"]}
        self.assertEqual(formats, {"j2k", "htj2k", "jp2", "jph"})
        self.assertTrue(any("error" in case["decode"] for case in cases))

    def test_inspection(self):
        for fixture in self.manifest["fixtures"]:
            with self.subTest(fixture=fixture["name"]):
                self.assertEqual(self.decoder(fixture).info, fixture["info"])

    def test_rendered_shape(self):
        for fixture in self.manifest["fixtures"]:
            decoder = self.decoder(fixture)
            shapes = [({}, fixture["rendered_shape"])] + [
                (icc_kwargs(case["request"]), case["rendered_shape"])
                for case in fixture["cases"]
                if "rendered_shape" in case
            ]
            for kwargs, expected in shapes:
                with self.subTest(fixture=fixture["name"], **kwargs):
                    if "error" in expected:
                        self.assert_refusal(
                            expected["error"], lambda: decoder.rendered_shape(**kwargs)
                        )
                    else:
                        self.assertEqual(decoder.rendered_shape(**kwargs), expected)

    def test_manifest_covers_the_icc_options(self):
        cases = [case for fixture in self.manifest["fixtures"] for case in fixture["cases"]]
        planes = {}
        parts = 0
        for case in cases:
            options = icc_kwargs(case["request"])
            if options and case["request"]["region"] is not None:
                # Such a part is refused when its options are lost.
                self.assertIn("planes", case["decode"])
                parts += 1
            elif options and case["request"]["mode"] == "rendered":
                intent = options.get("any_icc_profile")
                rendered = case["decode"].get("planes")
                planes[intent, options["icc_black_point_compensation"]] = (
                    rendered and (self.root / rendered).read_bytes()
                )
        self.assertEqual(parts, 2)
        self.assertEqual(len(planes), 10)
        self.assertIsNone(planes[None, False])
        # Each intent and compensation gives other samples, so a comparison
        # finds an option that has no effect.
        rendered = [samples for samples in planes.values() if samples is not None]
        self.assertEqual(len(rendered), 7)
        self.assertEqual(len(set(rendered)), 7)

    def test_describe(self):
        for fixture in self.manifest["fixtures"]:
            decoder = self.decoder(fixture)
            for index, case in enumerate(fixture["cases"]):
                with self.subTest(fixture=fixture["name"], case=index):
                    kwargs = request_kwargs(case["request"])
                    expected = case["describe"]
                    if "error" in expected:
                        self.assert_refusal(expected["error"], lambda: decoder.describe(**kwargs))
                    else:
                        self.assertEqual(decoder.describe(**kwargs), expected)

    def test_rendered_descriptions(self):
        for fixture in self.manifest["fixtures"]:
            data = (self.root / fixture["file"]).read_bytes()
            decoders = [(emuella_j2k.Decoder(data), None)]
            if fixture["info"]["container"] is not None:
                decoders.append((emuella_j2k.SourceFileDecoder(io.BytesIO(data)), "source"))
            for index, case in enumerate(fixture["cases"]):
                kwargs = request_kwargs(case["request"])
                if kwargs.pop("mode") != "rendered":
                    continue
                for decoder, key in decoders:
                    with self.subTest(fixture=fixture["name"], case=index, source=key):
                        answers = case[key] if key else case
                        expected = answers["describe_rendered"]
                        decoded = answers["decode"]
                        if "error" in expected:
                            self.assert_refusal(
                                expected["error"], lambda: decoder.describe_rendered(**kwargs)
                            )
                            self.assertEqual(expected, decoded)
                            continue
                        described = decoder.describe_rendered(**kwargs)
                        self.assertEqual(described, expected)
                        self.assertEqual(
                            described,
                            {name: decoded[name] for name in ("width", "height", "color_model", "components")},
                        )
                        for channel in described["components"]:
                            self.assertIsNone(channel["source_component"])

    def test_mixed_opacity_and_premultiplication(self):
        for name, model in (("alpha", "rgba"), ("premultiplied", "rgba_premultiplied")):
            data = (self.root / f"container-{name}.jp2").read_bytes()
            for decoder in (emuella_j2k.Decoder(data), emuella_j2k.SourceFileDecoder(io.BytesIO(data))):
                with self.subTest(model=model, decoder=type(decoder).__name__):
                    plan = decoder.describe_rendered()
                    self.assertEqual(plan["color_model"], model)
                    channels = plan["components"]
                    self.assertEqual([c["precision"] for c in channels], [8, 8, 8, 12])
                    self.assertEqual([c["dtype"] for c in channels], ["uint8"] * 3 + ["uint16"])
                    self.assertEqual(channels, decoder.decode(mode="rendered").components)

    def test_decode_refusals(self):
        for fixture in self.manifest["fixtures"]:
            decoder = self.decoder(fixture)
            for index, case in enumerate(fixture["cases"]):
                expected = case["decode"]
                if "error" not in expected:
                    continue
                with self.subTest(fixture=fixture["name"], case=index):
                    kwargs = request_kwargs(case["request"])
                    self.assert_refusal(expected["error"], lambda: decoder.decode(**kwargs))

    def test_decode_arrays(self):
        compared = 0
        for fixture in self.manifest["fixtures"]:
            decoder = self.decoder(fixture)
            for index, case in enumerate(fixture["cases"]):
                expected = case["decode"]
                if "error" in expected:
                    continue
                with self.subTest(fixture=fixture["name"], case=index):
                    image = decoder.decode(**request_kwargs(case["request"]))
                    self.assertIsInstance(image, emuella_j2k.DecodedImage)
                    self.assertEqual(image.width, expected["width"])
                    self.assertEqual(image.height, expected["height"])
                    self.assertEqual(image.color_model, expected["color_model"])
                    self.assertEqual(image.components, expected["components"])
                    self.assertIsInstance(image.planes, tuple)
                    planes = expected_planes(self.root, expected)
                    self.assertEqual(len(image.planes), len(planes))
                    for array, component, plane in zip(
                        image.planes, expected["components"], planes
                    ):
                        self.assertIsInstance(array, numpy.ndarray)
                        self.assertEqual(array.dtype, numpy.dtype(component["dtype"]))
                        self.assertEqual(array.shape, (component["height"], component["width"]))
                        self.assertTrue(array.flags["C_CONTIGUOUS"])
                        self.assertEqual(array.tolist(), plane)
                    compared += 1
        self.assertGreater(compared, 0)

    def test_signed_and_byte_swapped_arrays(self):
        for dtype, precision, values in (
            ("i1", 8, [-128, -1, 0, 1, 27, 127]),
            ("<i2", 16, [-32768, -511, 0, 1, 259, 32767]),
            (">i2", 16, [-32768, -511, 0, 1, 259, 32767]),
            (">u2", 16, [0, 0xFEDC, 0x0123, 243, 304, 65535]),
            ("i4", 24, [-8388608, -511, 0, 1, 259, 8388607]),
        ):
            samples = numpy.array(values, dtype=dtype).reshape(2, 3)
            data = emuella_j2k.Encoder().encode(samples, precision=precision)
            for decoder in (emuella_j2k.Decoder(data), emuella_j2k.SourceDecoder(io.BytesIO(data))):
                with self.subTest(dtype=dtype, decoder=type(decoder).__name__):
                    desc = decoder.describe()["components"][0]
                    self.assertEqual(desc["precision"], precision)
                    self.assertEqual(desc["signed"], samples.dtype.kind == "i")
                    self.assertEqual(desc["dtype"], samples.dtype.name)
                    plane = decoder.decode().planes[0]
                    self.assertEqual(plane.dtype, samples.dtype.newbyteorder("="))
                    self.assertEqual(plane.shape, (2, 3))
                    self.assertTrue(plane.flags.c_contiguous)
                    numpy.testing.assert_array_equal(plane, samples)

    def test_plane_survives_image_and_decoder_and_owns_its_samples(self):
        data = (self.root / "container-alpha.jp2").read_bytes()
        for opener in (emuella_j2k.Decoder, emuella_j2k.SourceFileDecoder):
            with self.subTest(decoder=opener.__name__):
                decoder = opener(data if opener is emuella_j2k.Decoder else io.BytesIO(data))
                image = decoder.decode(mode="rendered")
                alpha = image.planes[-1]
                self.assertFalse(numpy.shares_memory(alpha, image.planes[0]))
                saved = alpha.copy()
                alpha[0, 0] ^= 1
                fresh = decoder.decode(mode="rendered").planes[-1]
                self.assertFalse(numpy.shares_memory(alpha, fresh))
                del image, decoder
                numpy.testing.assert_array_equal(fresh, saved)
                self.assertNotEqual(alpha[0, 0], saved[0, 0])

    def test_concurrent_decodes_share_one_decoder(self):
        fixture = self.manifest["fixtures"][0]
        case = next(case for case in fixture["cases"] if "error" not in case["decode"])
        decoder = self.decoder(fixture)
        kwargs = request_kwargs(case["request"])
        expected = [plane.tolist() for plane in decoder.decode(**kwargs).planes]
        results = [None] * 4

        def run(slot):
            results[slot] = [plane.tolist() for plane in decoder.decode(**kwargs).planes]

        threads = [threading.Thread(target=run, args=(slot,)) for slot in range(len(results))]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(results, [expected] * len(results))


class Refusals(unittest.TestCase):
    """Bad requests and damaged input fail closed with typed exceptions."""

    @classmethod
    def setUpClass(cls):
        cls.root, manifest = load_manifest()
        files = {fixture["name"]: fixture["file"] for fixture in manifest["fixtures"]}
        cls.codestream = (cls.root / files["general-part1"]).read_bytes()
        cls.jp2 = (cls.root / files["container-grey"]).read_bytes()

    def test_exception_hierarchy(self):
        self.assertTrue(issubclass(emuella_j2k.J2kError, Exception))
        for name in EXCEPTIONS:
            with self.subTest(exception=name):
                self.assertTrue(issubclass(getattr(emuella_j2k, name), emuella_j2k.J2kError))

    def test_unsupported_feature_is_per_exception(self):
        self.assertIsNone(emuella_j2k.UnsupportedError.feature)
        own = emuella_j2k.UnsupportedError("not supported")
        self.assertIsNone(own.feature)
        with self.assertRaises(emuella_j2k.UnsupportedError) as raised:
            emuella_j2k.Decoder(self.jp2).describe(mode="rendered")
        self.assertEqual(raised.exception.feature, "component_layout")
        self.assertIsNone(own.feature)
        self.assertIsNone(emuella_j2k.UnsupportedError().feature)
        self.assertFalse(hasattr(emuella_j2k.J2kError, "feature"))

    def test_integers_outside_the_binding_types(self):
        for decoder in (
            emuella_j2k.Decoder(self.jp2),
            emuella_j2k.SourceDecoder(io.BytesIO(self.codestream)),
            emuella_j2k.SourceFileDecoder(io.BytesIO(self.jp2)),
        ):
            for kwargs in ({"region": (-1, 0, 1, 1)}, {"reduce": 300}, {"max_output_samples": 1 << 64}):
                with self.subTest(decoder=type(decoder).__name__, arguments=kwargs):
                    for call in (decoder.decode, decoder.describe):
                        with self.assertRaises(OverflowError):
                            call(**kwargs)
                    if not isinstance(decoder, emuella_j2k.SourceDecoder):
                        with self.assertRaises(OverflowError):
                            decoder.describe_rendered(**kwargs)

    def test_empty_input(self):
        with self.assertRaises(emuella_j2k.InvalidInputError):
            emuella_j2k.Decoder(b"")

    def test_damaged_signature(self):
        damaged = bytearray(self.jp2)
        damaged[5] ^= 0xFF
        with self.assertRaises(emuella_j2k.InvalidInputError):
            emuella_j2k.Decoder(bytes(damaged))

    def test_missing_packets(self):
        path = self.root / "missing-packets.j2k"
        for decoder in (emuella_j2k.Decoder(path.read_bytes()), emuella_j2k.SourceDecoder(path)):
            with self.subTest(decoder=type(decoder).__name__):
                with self.assertRaises(emuella_j2k.InvalidInputError) as failure:
                    decoder.decode()
                self.assertIn("missing packets", str(failure.exception))
                self.assertIn("tile 1", str(failure.exception))
                self.assertFalse(hasattr(failure.exception, "feature"))

    def test_truncated_inputs(self):
        for name, data in (("codestream", self.codestream), ("jp2", self.jp2)):
            with self.subTest(input=name):
                with self.assertRaises(emuella_j2k.InvalidInputError):
                    emuella_j2k.Decoder(data[: len(data) // 2]).decode()

    def test_input_must_be_bytes(self):
        with self.assertRaises(TypeError):
            emuella_j2k.Decoder("not bytes")

    def test_request_arguments(self):
        decoder = emuella_j2k.Decoder(self.codestream)
        for kwargs in (
            {"mode": "pixels"},
            {"component_domain": "native"},
            {"mode": "rendered", "component_domain": "codestream"},
            {"max_quality_layers": 0},
            {"max_threads": 0},
            {"region": (0, 0, 0, 1)},
            {"components": [9]},
            {"any_icc_profile": "relative"},
            {"mode": "rendered", "any_icc_profile": ""},
        ):
            with self.subTest(**{key: str(value) for key, value in kwargs.items()}):
                with self.assertRaises(emuella_j2k.InvalidArgumentError):
                    decoder.decode(**kwargs)
                with self.assertRaises(emuella_j2k.InvalidArgumentError):
                    decoder.describe(**kwargs)

    def test_rendered_shape_arguments(self):
        decoder = emuella_j2k.Decoder(self.jp2)
        with self.assertRaises(emuella_j2k.InvalidArgumentError):
            decoder.rendered_shape(any_icc_profile="relative")
        with self.assertRaises(TypeError):
            decoder.rendered_shape("perceptual")

    def test_output_sample_limit(self):
        decoder = emuella_j2k.Decoder(self.codestream)
        with self.assertRaises(emuella_j2k.ResourceLimitError):
            decoder.decode(max_output_samples=1)

    def test_requests_are_keyword_only(self):
        decoder = emuella_j2k.Decoder(self.codestream)
        with self.assertRaises(TypeError):
            decoder.decode("components")


class ExistingSurface(unittest.TestCase):
    """The binding's earlier names keep their meaning."""

    def test_version(self):
        self.assertIsInstance(emuella_j2k.version(), str)

    def test_htj2k_codec(self):
        self.assertTrue(hasattr(emuella_j2k, "Htj2kCodec"))
        for name in ("encode", "decode", "workload_profile"):
            self.assertTrue(callable(getattr(emuella_j2k.Htj2kCodec, name)))


if __name__ == "__main__":
    unittest.main()
