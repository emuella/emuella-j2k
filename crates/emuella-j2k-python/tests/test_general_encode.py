"""The Python binding's general encode against the Rust facade's bytes.

`EMUELLA_PYTHON_FIXTURES` names a directory written by the
`python_binding_fixtures` example of `emuella-j2k-test-support`, whose
`encode.json` has the arguments of each call and the facade's answer. Those
comparisons make their arrays with `memoryview` and `ctypes`, because encoding
needs no numpy. Round trips and other array layouts use numpy.
"""

import ctypes
import io
import json
import os
import pathlib
import subprocess
import sys
import threading
import time
import unittest
import uuid

import numpy

import emuella_j2k

FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")

CTYPES = {
    "H": ctypes.c_uint16,
    "h": ctypes.c_int16,
    "I": ctypes.c_uint32,
    "i": ctypes.c_int32,
}


def grey(height=8, width=8):
    """A small array of bytes without numpy."""
    samples = bytes((x * 9 + y * 5) % 256 for y in range(height) for x in range(width))
    return memoryview(samples).cast("B", shape=[height, width])


def array(samples, item_format, shape):
    """An array by the buffer protocol alone."""
    if not item_format.startswith(">"):
        return memoryview(samples).cast(item_format, shape=shape)
    kind = CTYPES[item_format[1:]].__ctype_be__
    for side in reversed(shape):
        kind = kind * side
    return kind.from_buffer_copy(samples)


class Case:
    """The Python objects that a case of the manifest describes."""

    def __init__(self, root, case, make_array=array):
        self.root = root
        self.case = case
        self.make_array = make_array

    def value(self, value):
        """An argument: a list becomes a tuple, and a file its bytes."""
        if isinstance(value, list):
            return tuple(self.value(item) for item in value)
        if isinstance(value, dict) and "file" in value:
            return (self.root / value["file"]).read_bytes()
        if isinstance(value, dict) and "size" in value:
            return emuella_j2k.derived_step_for_size(**value)
        return value

    def arguments(self, arguments):
        return {name: self.value(value) for name, value in arguments.items()}

    def image(self, image):
        if isinstance(image, list):
            return [self.image(component) for component in image]
        if "component" in image:
            arguments = self.arguments(image)
            arguments["samples"] = self.image(arguments.pop("component"))
            if "coding" in arguments:
                arguments["coding"] = self.coding(image["coding"])
            if isinstance(image.get("region"), dict):
                arguments["region"] = self.image(image["region"])
            return emuella_j2k.Component(**arguments)
        return self.make_array(self.value(image["samples"]), image["format"], image["shape"])

    def coding(self, coding):
        return emuella_j2k.Coding(**self.arguments(coding))

    def volumes(self, volumes):
        return [emuella_j2k.ProgressionVolume(**self.arguments(volume)) for volume in volumes]

    def encoder(self):
        described = self.case.get("encoder", {})
        arguments = self.arguments(described)
        if "coding" in described:
            arguments["coding"] = self.coding(described["coding"])
        if "progression_volumes" in described:
            arguments["progression_volumes"] = self.volumes(described["progression_volumes"])
        if "tile_progressions" in described:
            arguments["tile_progressions"] = [
                (tile, self.volumes(volumes)) for tile, volumes in described["tile_progressions"]
            ]
        return emuella_j2k.Encoder(**arguments)

    def file(self):
        arguments = self.arguments(self.case["file"])
        if "palette" in arguments:
            arguments["palette"] = emuella_j2k.Palette(**self.arguments(arguments["palette"]))
        return emuella_j2k.FileOptions(**arguments)

    def requirements(self):
        return self.encoder().requirements(
            self.image(self.case["image"]), **self.arguments(self.case.get("call", {}))
        )

    def run(self):
        if "codestream" in self.case:
            return emuella_j2k.wrap_codestream(self.value(self.case["codestream"]), self.file())
        image = self.image(self.case["image"])
        arguments = self.arguments(self.case.get("call", {}))
        if "file" in self.case:
            return self.encoder().encode_file(image, self.file(), **arguments)
        return self.encoder().encode(image, **arguments)


class FacadeParity(unittest.TestCase):
    """Every case returns the facade's bytes or raises its refusal."""

    @classmethod
    def setUpClass(cls):
        if not FIXTURES:
            raise unittest.SkipTest("EMUELLA_PYTHON_FIXTURES is not set")
        cls.root = pathlib.Path(FIXTURES)
        cls.cases = json.loads((cls.root / "encode.json").read_text(encoding="utf-8"))["cases"]

    def assert_answer(self, expected, call):
        if "error" not in expected:
            answer = call()
            if "file" in expected:
                self.assertIsInstance(answer, bytes)
                self.assertTrue(answer == (self.root / expected["file"]).read_bytes())
            else:
                self.assertEqual(answer, expected)
            return
        refusal = expected["error"]
        with self.assertRaises(emuella_j2k.J2kError) as raised:
            call()
        self.assertIs(type(raised.exception), getattr(emuella_j2k, refusal["exception"]))
        self.assertEqual(str(raised.exception), refusal["message"])
        if refusal["feature"] is not None:
            self.assertEqual(raised.exception.feature, refusal["feature"])
        for name, value in refusal["attributes"].items():
            self.assertEqual(getattr(raised.exception, name), value, name)

    def test_manifest_covers_every_outcome(self):
        results = [case["result"] for case in self.cases]
        raised = {result["error"]["exception"] for result in results if "error" in result}
        self.assertEqual(
            raised,
            {
                "InvalidArgumentError",
                "SampleRangeError",
                "LayerTargetError",
                "InvalidInputError",
                "ResourceLimitError",
            },
        )
        # Beside the refusals, each case is an encode or a file of its own.
        self.assertGreater(sum("file" in result for result in results), 60)

    def test_bytes_and_refusals(self):
        for case in self.cases:
            with self.subTest(case=case["name"]):
                self.assert_answer(case["result"], Case(self.root, case).run)

    def test_files_give_the_profile_they_were_written_with(self):
        written = 0
        for case in self.cases:
            color = case.get("file", {}).get("color")
            if not isinstance(color, list) or "file" not in case["result"]:
                continue
            written += 1
            profile = (self.root / color[1]["file"]).read_bytes()
            expected = [{"specification": 0, "method": color[0], "profile": profile}]
            path = self.root / case["result"]["file"]
            with self.subTest(case=case["name"]):
                data = path.read_bytes()
                self.assertEqual(emuella_j2k.read_file_icc_profiles(data), expected)
                self.assertEqual(emuella_j2k.read_source_file_icc_profiles(path), expected)
        self.assertGreater(written, 1)

    def test_requirements(self):
        for case in self.cases:
            if "requirements" in case:
                with self.subTest(case=case["name"]):
                    self.assert_answer(
                        case["requirements"], Case(self.root, case).requirements
                    )

    def test_profiles(self):
        answers = {}
        for case in self.cases:
            if "encoder" in case:
                encoder = Case(self.root, case).encoder()
                with self.subTest(case=case["name"]):
                    self.assertEqual(
                        [encoder.max_frame_bytes, encoder.max_component_bytes],
                        case["profile_bytes"],
                    )
                if "profile" in case["encoder"]:
                    answers[case["name"]] = case["result"]
        # The codestream declares its profile, and other cases break one.
        for name, declared in (("cinema-2k", 3), ("cinema-4k", 4)):
            codestream = (self.root / answers.pop(name)["file"]).read_bytes()
            self.assertEqual(int.from_bytes(codestream[6:8], "big"), declared)
        self.assertEqual(len(answers), 3)
        for answer in answers.values():
            self.assertEqual(answer["error"]["exception"], "InvalidArgumentError")

    def test_numpy_arrays_of_any_strides(self):
        def contiguous(samples, item_format, shape):
            return numpy.frombuffer(samples, item_format).reshape(shape)

        def fortran(*arguments):
            return numpy.asfortranarray(contiguous(*arguments))

        def reversed_axes(*arguments):
            flipped = contiguous(*arguments)
            step = (slice(None, None, -1),) * flipped.ndim
            return flipped[step].copy()[step]

        def spread(*arguments):
            whole = contiguous(*arguments)
            wide = numpy.zeros([2 * side for side in whole.shape], whole.dtype)
            step = (slice(None, None, 2),) * whole.ndim
            wide[step] = whole
            return wide[step]

        for make in (contiguous, fortran, reversed_axes, spread):
            for case in self.cases:
                if "image" in case:
                    with self.subTest(case=case["name"], array=make.__name__):
                        self.assert_answer(case["result"], Case(self.root, case, make).run)

    def test_encoding_imports_no_numpy(self):
        script = """
import sys
sys.modules["numpy"] = None  # an import of numpy now fails
import emuella_j2k
image = memoryview(bytes(range(64))).cast("B", shape=[8, 8])
encoder = emuella_j2k.Encoder()
codestream = encoder.encode(image)
booleans = memoryview(bytes([0, 1, 2, 255])).cast("?", shape=[1, 4])
logical = memoryview(bytes([0, 1, 1, 1])).cast("B", shape=[1, 4])
assert encoder.encode(booleans) == encoder.encode(logical, precision=1)
file = encoder.encode_file(image, emuella_j2k.FileOptions("grayscale"))
decoder = emuella_j2k.Decoder(file)
assert decoder.info["format"] == "jp2"
assert decoder.describe_rendered()["components"][0]["dtype"] == "uint8"
sys.stdout.buffer.write(codestream)
"""
        run = subprocess.run([sys.executable, "-B", "-c", script], capture_output=True)
        self.assertEqual(run.returncode, 0, run.stderr.decode())
        image = memoryview(bytes(range(64))).cast("B", shape=[8, 8])
        self.assertEqual(run.stdout, emuella_j2k.Encoder().encode(image))

    def test_threads_share_an_encoder(self):
        case = next(case for case in self.cases if case["name"] == "classic-bytes")
        expected = (self.root / case["result"]["file"]).read_bytes()
        described = Case(self.root, case)
        encoder, image = described.encoder(), described.image(case["image"])
        results = [None] * 8

        def work(index):
            results[index] = encoder.encode(image)

        threads = [threading.Thread(target=work, args=(index,)) for index in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertTrue(all(result == expected for result in results))


class Arguments(unittest.TestCase):
    """The refusals that the binding makes itself."""

    def refuse(self, pattern, call, exception=None):
        with self.assertRaisesRegex(exception or emuella_j2k.InvalidArgumentError, pattern):
            call()

    def test_exceptions_have_the_common_base(self):
        for name in ("SampleRangeError", "LayerTargetError"):
            self.assertTrue(
                issubclass(getattr(emuella_j2k, name), emuella_j2k.InvalidArgumentError)
            )
        self.assertTrue(issubclass(emuella_j2k.CancelledError, emuella_j2k.J2kError))

    def test_arrays(self):
        encoder = emuella_j2k.Encoder()
        for image, pattern in (
            (memoryview(bytes(32)).cast("f", shape=[2, 4]), "format 'f'"),
            (memoryview(bytes(32)).cast("d", shape=[2, 2]), "format 'd'"),
            (memoryview(bytes(8)).cast("c", shape=[2, 4]), "format 'c'"),
            (bytes(8), "two or three dimensions, not \\[8\\]"),
            (memoryview(bytes(16)).cast("B", shape=[2, 2, 2, 2]), "two or three dimensions"),
            (memoryview(bytes(16)).cast("I", shape=[2, 2]), "`precision`.*32-bit items"),
            (memoryview(bytes(32)).cast("q", shape=[2, 2]), "`precision`.*64-bit items"),
            ([memoryview(bytes(8)).cast("B", shape=[2, 2, 2])], "\\(height, width\\)"),
            ([], "component"),
            (memoryview(b"").cast("B"), "no samples"),
            ((ctypes.c_uint8 * 0 * 4)(), "no samples"),
        ):
            with self.subTest(pattern=pattern):
                self.refuse(pattern, lambda: encoder.encode(image))
        for image in (None, 7, "text", [None], {"a": 1}, iter([grey()])):
            with self.subTest(image=image):
                self.refuse("", lambda: encoder.encode(image), TypeError)
        self.refuse("8-bit items cannot hold 9", lambda: encoder.encode(grey(), precision=9))
        self.refuse("'HWC', 'CHW'", lambda: encoder.encode(grey(), layout="WHC"))

    def test_regions(self):
        encoder = emuella_j2k.Encoder()

        def encode(region, samples=None):
            samples = grey(4, 8) if samples is None else samples
            return encoder.encode(emuella_j2k.Component(samples, region=region))

        for region, pattern in (
            (grey(4, 4), "`region`: the mask has the shape \\[4, 4\\], and its component \\[4, 8\\]"),
            (grey(8, 4), "`region`: the mask has the shape"),
            (memoryview(bytes(32)), "`region`: the mask has the shape \\[32\\]"),
            (memoryview(bytes(32)).cast("B", shape=[4, 8, 1]), "`region`: the mask has the shape"),
            (memoryview(b"").cast("B"), "`region`: an array of shape \\[0\\]"),
            (memoryview(bytes(64)).cast("H", shape=[4, 8]), "`region`: a mask .* format 'H'"),
            (memoryview(bytes(128)).cast("f", shape=[4, 8]), "`region`: a mask .* format 'f'"),
            (memoryview(bytes(32)).cast("c", shape=[4, 8]), "`region`: a mask .* format 'c'"),
            ((0, 0, 0, 1), "`region`"),
            ((1, 0, 8, 4), "`region`"),
        ):
            with self.subTest(pattern=pattern):
                self.refuse(pattern, lambda: encode(region))
        for region, exception in (
            ([0, 0, 1, 1], TypeError),
            ("mask", TypeError),
            (7, TypeError),
            ((0, 0, 1), ValueError),
            ((0, 0, 1, None), TypeError),
            ((0, 0, 1, -1), OverflowError),
            ((0, 0, 1, 1 << 32), OverflowError),
        ):
            with self.subTest(region=region):
                self.refuse("", lambda: encode(region), exception)
        # The mask is one of the component's own rows and columns.
        half = emuella_j2k.Component(grey(4, 4), separation=(2, 2), region=grey(4, 4))
        self.assertTrue(encoder.encode([grey(), half]))
        # A mask is read again by each encode, as the samples are.
        mask = bytearray(32)
        component = emuella_j2k.Component(
            grey(4, 8), region=memoryview(mask).cast("B", shape=[4, 8])
        )
        empty = encoder.encode(component)
        mask[9] = 1
        self.assertNotEqual(encoder.encode(component), empty)

    def test_shapes(self):
        encoder = emuella_j2k.Encoder()
        half = emuella_j2k.Component(grey(4, 4), separation=(2, 2))
        self.assertEqual(encoder.requirements([grey(), half])["component_samples"], 80)
        for call in (encoder.encode, encoder.requirements):
            wide = emuella_j2k.Component(grey(4, 5), separation=(2, 2))
            self.refuse(
                "component 1 has 4 rows of 4 samples in the image, and its array 4 of 5",
                lambda: call([grey(), wide]),
            )
            self.refuse("component 0 has 9 rows of 8", lambda: call(grey(), size=(8, 9)))
            self.refuse("component 1 has 8 rows of 8", lambda: call([grey(), grey(4, 4)]))
            self.refuse("`size`", lambda: call([half]))

    def test_an_unbounded_array_is_refused_before_it_is_copied(self):
        # One byte that claims to be 2^32 or 2^60 samples.
        encoder = emuella_j2k.Encoder(max_working_bytes=1 << 28)
        for side, limit in ((1 << 16, "max_working_bytes"), (1 << 30, "code-blocks")):
            image = numpy.broadcast_to(numpy.uint8(1), (side, side))
            for described in (image, emuella_j2k.Component(image, region=image)):
                with self.subTest(side=side):
                    self.refuse(
                        limit, lambda: encoder.encode(described), emuella_j2k.ResourceLimitError
                    )
        component = emuella_j2k.Component(grey(), region=image)
        self.refuse("`region`: the mask has the shape", lambda: encoder.encode(component))
        image = numpy.broadcast_to(numpy.uint8(1), (4, 4, 1 << 30))
        self.refuse("components", lambda: encoder.encode(image))

    def test_parameters(self):
        cases = (
            ("progression", lambda: emuella_j2k.Encoder(progression="LCRP")),
            ("progression", lambda: emuella_j2k.ProgressionVolume("lrcp")),
            ("tile_parts", lambda: emuella_j2k.Encoder(tile_parts="layer")),
            ("packet_headers", lambda: emuella_j2k.Encoder(packet_headers="none")),
            ("profile", lambda: emuella_j2k.Encoder(profile=("cinema", (24, 1)))),
            ("comments", lambda: emuella_j2k.Encoder(comments=["\u4e00"])),
            ("layers", lambda: emuella_j2k.Encoder(layers=("rate", [1]))),
            ("layers", lambda: emuella_j2k.Encoder(layers=("passes", [256]))),
            ("layers", lambda: emuella_j2k.Encoder(layers=("millibits_per_sample", [None]))),
            ("quantization", lambda: emuella_j2k.Encoder(quantization="lossless")),
            ("quantization", lambda: emuella_j2k.Encoder(quantization=(32, 0))),
            ("quantization", lambda: emuella_j2k.Encoder(quantization=(-1, 0))),
            ("quantization", lambda: emuella_j2k.Encoder(quantization=[(8, 0), (8, 2048)])),
            ("code_block_size", lambda: emuella_j2k.Coding(code_block_size=(48, 64))),
            ("code_block_size", lambda: emuella_j2k.Coding(code_block_size=(0, 64))),
            ("code_block_style", lambda: emuella_j2k.Coding(code_block_style=["lazy"])),
            ("block_coder", lambda: emuella_j2k.Coding(block_coder="ht")),
            ("ht_passes", lambda: emuella_j2k.Coding(ht_passes="cleanup")),
            ("ht_passes", lambda: emuella_j2k.Coding(block_coder="mixed", ht_passes="all")),
            ("precincts", lambda: emuella_j2k.Coding(precincts=[])),
            ("precincts", lambda: emuella_j2k.Coding(precincts=[(64, 64)] * 5)),
            ("precincts", lambda: emuella_j2k.Coding(precincts=[(64, 65)])),
            (
                "precincts",
                lambda: emuella_j2k.Coding(
                    decomposition_levels=99, precincts=[(64, 64)] * 100
                ),
            ),
            ("format", lambda: emuella_j2k.FileOptions("srgb", format="jpx")),
            ("color", lambda: emuella_j2k.FileOptions("rgb")),
            ("color", lambda: emuella_j2k.FileOptions(("icc", b""))),
            ("channels", lambda: emuella_j2k.FileOptions("srgb", channels=[(0, "alpha", None)])),
            ("channels", lambda: emuella_j2k.FileOptions("srgb", channels=[(0, "color", "red")])),
            ("metadata", lambda: emuella_j2k.FileOptions("srgb", metadata=[("exif", b"")])),
            (
                "metadata",
                lambda: emuella_j2k.FileOptions("srgb", metadata=[("uuid", b"short", b"")]),
            ),
            ("resolution", lambda: emuella_j2k.FileOptions("srgb", capture_resolution={})),
            ("palette", lambda: emuella_j2k.Palette([(8, False)], [[0], [1, 2]], [(0, 0)])),
        )
        for index, (parameter, call) in enumerate(cases):
            with self.subTest(case=index, parameter=parameter):
                self.refuse(f"invalid parameter `{parameter}`", call)

    def test_a_step_by_its_size(self):
        step = emuella_j2k.derived_step_for_size
        self.assertEqual(step(0.5, 8, 5), (13, 0))
        self.assertEqual(step(size=0.75, bits_per_sample=8, decomposition_levels=0), (9, 1024))
        for size in (0, -1, float("nan"), float("inf"), 1e-9, 1e9):
            with self.subTest(size=size):
                with self.assertRaisesRegex(
                    emuella_j2k.InvalidArgumentError, "`size`: .*no exponent of 0 to 31"
                ):
                    step(size, 8, 5)
        for name, arguments in (
            ("bits_per_sample", (0.5, 256, 5)),
            ("decomposition_levels", (0.5, 8, -1)),
        ):
            with self.assertRaisesRegex(emuella_j2k.InvalidArgumentError, name):
                step(*arguments)
        for arguments in (("0.5", 8, 5), (0.5, 8.5, 5), (0.5, 8, None)):
            with self.assertRaises(TypeError):
                step(*arguments)

    def test_wrong_types(self):
        name = "12345678-1234-5678-1234-567812345678"
        for index, call in enumerate(
            (
                lambda: emuella_j2k.Encoder("LRCP"),
                lambda: emuella_j2k.Encoder(speed=1),
                lambda: emuella_j2k.Encoder(comments=[7]),
                lambda: emuella_j2k.Encoder(comments="text"),
                lambda: emuella_j2k.Encoder(quantization=7),
                lambda: emuella_j2k.Encoder(coding=7),
                lambda: emuella_j2k.Encoder(layers=5),
                lambda: emuella_j2k.Coding(code_block_style="bypass"),
                lambda: emuella_j2k.FileOptions(),
                lambda: emuella_j2k.FileOptions("srgb", metadata=[("xml", "text")]),
                lambda: emuella_j2k.FileOptions("srgb", metadata=[("uuid", name, b"")]),
                lambda: emuella_j2k.FileOptions("srgb", metadata=[("uuid_info", [name], "")]),
                lambda: emuella_j2k.wrap_codestream(b"", None),
                lambda: emuella_j2k.wrap_codestream("text", emuella_j2k.FileOptions("srgb")),
            )
        ):
            with self.subTest(case=index), self.assertRaises(TypeError):
                call()
        for box in ((), ("xml",)):
            with self.subTest(box=box), self.assertRaises(ValueError):
                emuella_j2k.FileOptions("srgb", metadata=[box])
        with self.assertRaises(OverflowError):
            emuella_j2k.Encoder(guard_bits=-1)

    def test_a_uuid_object_is_its_bytes(self):
        identity = uuid.UUID("12345678-1234-5678-1234-567812345678")
        encoder = emuella_j2k.Encoder()
        files = [
            encoder.encode_file(
                grey(), emuella_j2k.FileOptions("grayscale", metadata=[("uuid", name, b"x")])
            )
            for name in (identity, identity.bytes)
        ]
        self.assertEqual(files[0], files[1])
        self.assertIn(identity.bytes + b"x", files[0])


class InterpreterLock(unittest.TestCase):
    """Other threads run while one encodes."""

    # Seconds of work for a build without optimisation, unless it is stopped.
    SIDE = 3000
    SAMPLES = (bytes(range(256)) * (SIDE * SIDE // 256 + 1))[: SIDE * SIDE]
    IMAGE = memoryview(SAMPLES).cast("B", shape=[SIDE, SIDE])

    def test_another_thread_runs_and_cancels(self):
        # The encode takes far longer than the wait. Only a thread that runs
        # during it can set the flag, so an encode that held the interpreter
        # lock would never be cancelled.
        encoder = emuella_j2k.Encoder(max_threads=1)
        flag = emuella_j2k.CancelFlag()
        self.assertFalse(flag.cancelled)
        started = threading.Event()

        def cancel():
            started.wait()
            time.sleep(0.05)
            flag.cancel()

        thread = threading.Thread(target=cancel)
        thread.start()
        started.set()
        with self.assertRaises(emuella_j2k.CancelledError):
            encoder.encode(self.IMAGE, cancel=flag)
        thread.join()
        self.assertTrue(flag.cancelled)

    def test_a_set_flag_stops_a_file_too(self):
        flag = emuella_j2k.CancelFlag()
        flag.cancel()
        with self.assertRaises(emuella_j2k.CancelledError):
            emuella_j2k.Encoder().encode_file(
                grey(), emuella_j2k.FileOptions("grayscale"), cancel=flag
            )
        # The flag is of the call, not of the encoder.
        unset = emuella_j2k.CancelFlag()
        self.assertTrue(emuella_j2k.Encoder().encode(grey(), cancel=unset))


class BooleanSamples(unittest.TestCase):
    """A buffer of format '?' can store True as any non-zero byte."""

    def setUp(self):
        self.storage = bytes([0, 1, 2, 255])
        self.view = memoryview(self.storage).cast("?", shape=[1, 4])
        self.array = numpy.frombuffer(self.storage, dtype=bool).reshape(1, 4)
        self.expected = numpy.array([[0, 1, 1, 1]], dtype=numpy.uint8)
        self.encoder = emuella_j2k.Encoder()

    def test_samples_at_default_and_explicit_precision(self):
        file = emuella_j2k.FileOptions("grayscale")
        for options in ({}, {"precision": 8}):
            bits = options.get("precision", 1)
            for name, image in (("memoryview", self.view), ("numpy", self.array)):
                with self.subTest(image=name, options=options, route="encode"):
                    self.assertEqual(self.encoder.component_depths(image, **options), [bits])
                    data = self.encoder.encode(image, **options)
                    (plane,) = emuella_j2k.Decoder(data).decode().planes
                    numpy.testing.assert_array_equal(plane, self.expected)
                    self.assertEqual(data, self.encoder.encode(self.expected, precision=bits))
                with self.subTest(image=name, options=options, route="encode_file"):
                    data = self.encoder.encode_file(image, file, **options)
                    (plane,) = emuella_j2k.Decoder(data).decode(mode="components").planes
                    numpy.testing.assert_array_equal(plane, self.expected)
                with self.subTest(image=name, options=options, route="encode_frame"):
                    stream = io.BytesIO()
                    with emuella_j2k.Mj2Writer(stream, 600) as film:
                        track = film.add_video_track(10, file)
                        film.encode_frame(track, image, self.encoder, 1, **options)
                    movie = emuella_j2k.Mj2Movie(stream.getvalue())
                    (plane,) = movie.decode(track, 0).planes
                    numpy.testing.assert_array_equal(plane, self.expected)

    def test_strides_layouts_and_decorrelation(self):
        # Make the views before interpreting the bytes as booleans.
        storage = numpy.array([[0, 1, 2, 255], [2, 0, 255, 0]], dtype=numpy.uint8)
        planar = storage.reshape(2, 1, 4)[:, :, ::-1].view(bool)
        expected = [self.expected[:, ::-1], numpy.array([[0, 1, 0, 1]], dtype=numpy.uint8)]
        images = (
            (memoryview(planar), "CHW"),
            (numpy.moveaxis(planar, 0, 2), "HWC"),
            ([emuella_j2k.Component(planar[0]), planar[1]], "HWC"),
        )
        for image, layout in images:
            for options in ({}, {"precision": 8}):
                case = dict(layout=layout, kind=type(image), options=options)
                with self.subTest(**case, route="encode"):
                    data = self.encoder.encode(image, layout=layout, **options)
                    planes = emuella_j2k.Decoder(data).decode().planes
                    numpy.testing.assert_array_equal(planes, expected)
                with self.subTest(**case, route="decorrelation"):
                    bits = options.get("precision", 1)
                    found = self.encoder.decorrelation(image, [0, 1], 1, layout=layout, **options)
                    reference = self.encoder.decorrelation(expected, [0, 1], 1, precision=bits)
                    for key in ("array", "offsets", "variances"):
                        numpy.testing.assert_array_equal(found[key], reference[key])
        self.assertEqual(storage.tobytes(), self.storage + bytes([2, 0, 255, 0]))

    def test_integer_bytes_keep_their_values(self):
        for code, values in (("B", [0, 1, 2, 255]), ("b", [0, 1, 2, -1])):
            image = memoryview(self.storage).cast(code, shape=[1, 4])
            data = self.encoder.encode(image)
            (plane,) = emuella_j2k.Decoder(data).decode().planes
            numpy.testing.assert_array_equal(plane, [values])
            with self.assertRaises(emuella_j2k.SampleRangeError):
                self.encoder.encode(image, precision=1)

    def test_mixed_components_and_region(self):
        integers = memoryview(self.storage).cast("B", shape=[1, 4])
        component = emuella_j2k.Component(self.array, precision=8, region=self.view)
        reference = emuella_j2k.Component(self.expected, region=self.expected)
        self.assertEqual(
            self.encoder.encode([component, integers]),
            self.encoder.encode([reference, integers]),
        )

    def test_limits_and_cancellation(self):
        needs = self.encoder.requirements(self.view)
        limited = emuella_j2k.Encoder(max_working_bytes=needs["working_bytes"] - 1)
        with self.assertRaises(emuella_j2k.ResourceLimitError):
            limited.encode(self.view)
        cancel = emuella_j2k.CancelFlag()
        cancel.cancel()
        with self.assertRaises(emuella_j2k.CancelledError):
            self.encoder.encode(self.view, cancel=cancel)


class RoundTrips(unittest.TestCase):
    """Arrays come back from the codec as they went in."""

    def noise(self, shape, dtype, bits):
        generator = numpy.random.default_rng(len(shape) * bits)
        signed = numpy.issubdtype(dtype, numpy.signedinteger)
        lowest = -(1 << bits - 1) if signed else 0
        return generator.integers(lowest, lowest + (1 << bits), shape).astype(dtype)

    def decoded(self, data):
        return emuella_j2k.Decoder(data).decode().planes

    def assert_round_trip(self, dtype, bits):
        image = self.noise((21, 34), numpy.dtype(dtype), bits)
        for coder in ("classic", "high_throughput"):
            with self.subTest(dtype=dtype, bits=bits, coder=coder):
                encoder = emuella_j2k.Encoder(coding=emuella_j2k.Coding(block_coder=coder))
                (plane,) = self.decoded(encoder.encode(image, precision=bits))
                self.assertTrue(numpy.array_equal(plane, image))

    def test_every_precision(self):
        for bits in range(1, 28):
            self.assert_round_trip("u4", bits)
            self.assert_round_trip("i4", bits)

    def test_every_type(self):
        for size in (1, 2, 4, 8):
            for kind in "ui":
                for order in "<>":
                    self.assert_round_trip(f"{order}{kind}{size}", 5)
                    self.assert_round_trip(f"{order}{kind}{size}", min(size * 8, 27))

    def test_booleans(self):
        image = self.noise((9, 14), numpy.uint8, 1).astype(bool)
        (plane,) = self.decoded(emuella_j2k.Encoder().encode(image))
        self.assertTrue(numpy.array_equal(plane.astype(bool), image))

    def test_every_layout(self):
        image = self.noise((23, 31, 3), numpy.uint16, 12)
        encoder = emuella_j2k.Encoder(component_transform=True, tile_size=(16, 16))
        expected = encoder.encode(image, precision=12)
        self.assertTrue(numpy.array_equal(numpy.dstack(self.decoded(expected)), image))
        planar = numpy.moveaxis(image, 2, 0)
        separate = [image[:, :, index] for index in range(3)]
        self.assertEqual(encoder.encode(planar, layout="CHW", precision=12), expected)
        self.assertEqual(encoder.encode(separate, precision=12), expected)
        self.assertEqual(encoder.encode(tuple(planar), precision=12), expected)

    def test_files(self):
        image = self.noise((23, 31, 4), numpy.uint8, 8)
        channels = [(0, "color", 1), (1, "color", 2), (2, "color", 3), (3, "opacity", "image")]
        resolution = {
            "vertical_numerator": 300, "vertical_denominator": 1, "vertical_exponent": 2,
            "horizontal_numerator": 299, "horizontal_denominator": 2, "horizontal_exponent": -1,
        }
        for file_format, coder in (("jp2", "classic"), ("jph", "high_throughput")):
            with self.subTest(format=file_format):
                encoder = emuella_j2k.Encoder(coding=emuella_j2k.Coding(block_coder=coder))
                options = emuella_j2k.FileOptions(
                    "srgb", format=file_format, channels=channels, capture_resolution=resolution
                )
                data = encoder.encode_file(image, options)
                self.assertEqual(
                    data, emuella_j2k.wrap_codestream(encoder.encode(image), options)
                )
                decoder = emuella_j2k.Decoder(data)
                self.assertEqual(decoder.info["format"], file_format)
                self.assertEqual(
                    decoder.info["container"]["capture_resolution"], resolution
                )
                rendered = decoder.decode(mode="rendered")
                self.assertEqual(rendered.color_model, "rgba")
                self.assertTrue(numpy.array_equal(numpy.dstack(rendered.planes), image))

    def test_a_region_is_exact_before_the_rest(self):
        # Each spelling of one region of the image, in a component of its own.
        image = self.noise((64, 80), numpy.uint8, 8)
        mask = numpy.zeros((64, 80), bool)
        mask[16:40, 24:56] = True
        whole = emuella_j2k.Encoder().encode(image)
        layers = ("bytes", [len(whole) * 3 // 5, None])
        encoder = emuella_j2k.Encoder(layers=layers)
        decoded = []
        for region in (
            (24, 16, 32, 24),
            mask,
            mask.astype("i1") * -3,
            numpy.asfortranarray(mask),
            numpy.pad(mask, 1)[1:-1, 1:-1],
            mask[::-1, ::-1].copy()[::-1, ::-1],
        ):
            data = encoder.encode(emuella_j2k.Component(image, region=region))
            decoder = emuella_j2k.Decoder(data)
            (first,) = decoder.decode(max_quality_layers=1).planes
            self.assertTrue(numpy.array_equal(first[mask], image[mask]))
            self.assertFalse(numpy.array_equal(first, image))
            self.assertTrue(numpy.array_equal(decoder.decode().planes[0], image))
            decoded.append(data)
        self.assertEqual(len(set(decoded)), 1)
        (first,) = emuella_j2k.Decoder(encoder.encode(image)).decode(max_quality_layers=1).planes
        self.assertFalse(numpy.array_equal(first[mask], image[mask]))

    def test_layers_approach_the_image(self):
        x = numpy.arange(96)
        image = ((numpy.sin(x / 9) + numpy.cos(x[:, None] / 7) + 2) * 60).astype(numpy.uint8)
        data = emuella_j2k.Encoder(layers=("bytes", [600, 1500, None])).encode(image)
        decoder = emuella_j2k.Decoder(data)
        planes = [decoder.decode(max_quality_layers=layers).planes[0] for layers in (1, 2, 3)]
        errors = [int(numpy.square(plane.astype(int) - image).sum()) for plane in planes]
        self.assertGreater(errors[0], errors[1])
        self.assertGreater(errors[1], errors[2])
        self.assertEqual(errors[2], 0)

    def test_the_array_is_not_kept_or_changed(self):
        image = self.noise((16, 16), numpy.uint8, 8)
        image.flags.writeable = False
        encoder = emuella_j2k.Encoder()
        first = encoder.encode(image)
        changed = image.copy()
        component = emuella_j2k.Component(changed)
        self.assertEqual(encoder.encode(component), first)
        changed[0, 0] ^= 255
        self.assertNotEqual(encoder.encode(component), first)
        # No view of the array remains, so it can be resized.
        changed.resize((8, 32), refcheck=False)


if __name__ == "__main__":
    unittest.main()
