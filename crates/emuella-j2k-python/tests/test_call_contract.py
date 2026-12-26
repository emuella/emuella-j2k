"""Representative calls supported by the built extension, including keyword defaults."""

import inspect
import unittest

from emuella_j2k import (
    CancelFlag,
    Decoder,
    Encoder,
    Htj2kCodec,
    JpxFile,
    Mj2Movie,
    SourceDecoder,
    SourceFileDecoder,
    version,
)


class CallContract(unittest.TestCase):
    def test_entry_points(self):
        for entry, parameters in (
            (version, "()"),
            (Htj2kCodec, "(layout='HWC', bit_depth=None)"),
            (Decoder, "(data)"),
            (SourceDecoder, "(source, *, max_header_bytes=None, max_markers=None, max_tile_parts=None)"),
            (SourceFileDecoder, "(source, *, max_boxes=None, max_bytes=None, max_header_bytes=None, "
                                "max_markers=None, max_tile_parts=None)"),
            (JpxFile, "(data, *, max_boxes=None, max_bytes=None)"),
            (Mj2Movie, "(source, *, max_file_bytes=None)"),
            (CancelFlag, "()"),
            (CancelFlag.cancel, "(self, /)"),
        ):
            with self.subTest(entry=entry):
                self.assertEqual(str(inspect.signature(entry)), parameters)

    def assert_request(self, method, defaults):
        receiver, *keywords = inspect.signature(method).parameters.values()
        self.assertEqual(receiver.kind, inspect.Parameter.POSITIONAL_ONLY)
        self.assertEqual([p.name for p in keywords], list(defaults))
        for parameter in keywords:
            self.assertEqual(parameter.kind, inspect.Parameter.KEYWORD_ONLY)
            default = defaults[parameter.name]
            self.assertIs(type(parameter.default), type(default))
            self.assertEqual(parameter.default, default)

    def test_decode_requests(self):
        native = dict(
            region=None, tile=None, reduce=0, components=None, max_quality_layers=None,
            component_domain="image", max_threads=None, max_output_samples=None,
        )
        icc = dict(any_icc_profile=None, icc_black_point_compensation=False)
        rendered = native | icc
        both = {"mode": "components"} | rendered
        for decoder, request in (
            (Decoder, both),
            (SourceDecoder, native),
            (SourceFileDecoder, both),
        ):
            with self.subTest(decoder=decoder):
                self.assert_request(decoder.describe, request)
                cancel = {} if decoder is Decoder else {"cancel": None}
                self.assert_request(decoder.decode, request | cancel)
                if decoder is not SourceDecoder:
                    self.assert_request(decoder.rendered_shape, icc)
                    self.assert_request(decoder.describe_rendered, rendered)

    def test_request_check_detects_incompatible_changes(self):
        def positional(self, /, reduce=0):
            pass

        def boolean(self, /, *, reduce=False):
            pass

        def changed(self, /, *, reduce=1):
            pass

        def renamed(self, /, *, reduction=0):
            pass

        for altered in (positional, boolean, changed, renamed):
            with self.subTest(altered=altered), self.assertRaises(AssertionError):
                self.assert_request(altered, {"reduce": 0})

    def test_encoder_defaults(self):
        # PyO3 presents some non-scalar defaults as Ellipsis. Exercise the
        # values by comparing an ordinary call with explicit options.
        samples = memoryview(bytes(range(24))).cast("B", shape=[2, 4, 3])
        explicit = Encoder(progression="LRCP", component_transform=False, tile_origin=(0, 0))
        self.assertEqual(
            Encoder().encode(samples),
            explicit.encode(samples, layout="HWC", precision=None, origin=(0, 0), cancel=None),
        )
