"""Check the instrumented extension, then mutate authored files and requests."""

from collections import Counter
import io
from pathlib import Path
import random
import sys
import unittest

module = Path(sys.argv[1]).resolve()
tests = Path(__file__).resolve().parents[1] / "crates/emuella-j2k-python/tests"
sys.path[:0] = [str(module.parent), str(tests)]

import emuella_j2k as j2k
import numpy
import test_general_decode as general


def exercise(opener, data, request):
    """Require a matching description and bounded arrays after every success."""
    if opener is j2k.SourceDecoder:
        request.pop("mode")
    try:
        decoder = opener(data if opener is j2k.Decoder else io.BytesIO(data))
        image = decoder.decode(**request)
    except j2k.AllocationFailedError:
        raise
    except (j2k.InvalidInputError, j2k.InvalidArgumentError, j2k.UnsupportedError,
            j2k.SourceError, j2k.ResourceLimitError):
        return "refused"

    if request.pop("mode", "components") == "rendered":
        description = decoder.describe_rendered(**request)
    else:
        description = decoder.describe(**request)
    assert description["components"] == image.components
    assert (description["width"], description["height"]) == (image.width, image.height)
    assert len(image.planes) == len(image.components) > 0
    assert sum(plane.size for plane in image.planes) <= request["max_output_samples"]
    for plane, component in zip(image.planes, image.components):
        assert plane.shape == (component["height"], component["width"])
        assert plane.dtype == numpy.dtype(component["dtype"])
        assert plane.flags.c_contiguous
    return "decoded"


def fuzz():
    root, manifest = general.load_manifest()
    rng = random.Random(200)
    counts = Counter()
    for fixture in manifest["fixtures"]:
        source = (root / fixture["file"]).read_bytes()
        positioned = j2k.SourceFileDecoder if fixture["info"]["container"] else j2k.SourceDecoder
        for index in range(32):
            data = bytearray(source)
            request = dict(mode=rng.choice(("rendered", "components")), max_threads=1,
                           max_output_samples=16384)
            if index % 4 == 0:
                del data[rng.randrange(len(data)):]
            elif index % 4 == 1:
                for _ in range(rng.randint(1, 3)):
                    data[rng.randrange(len(data))] ^= 1 << rng.randrange(8)
            elif index % 4 == 2:
                request.update(region=tuple(rng.randrange(12) for _ in range(4)),
                               reduce=rng.randrange(3))
            else:
                request.update(components=[rng.randrange(5) for _ in range(rng.randrange(4))],
                               max_output_samples=rng.choice((1, 16384)))
            for opener in (j2k.Decoder, positioned):
                try:
                    outcome = exercise(opener, bytes(data), request.copy())
                except Exception as error:
                    raise AssertionError(
                        f"{fixture['file']} case {index} {opener.__name__} {request}"
                    ) from error
                counts[opener.__name__, outcome] += 1
    for opener in (j2k.Decoder, j2k.SourceDecoder, j2k.SourceFileDecoder):
        decoded, refused = (counts[opener.__name__, label] for label in ("decoded", "refused"))
        print(f"{opener.__name__} seed 200, {decoded} decoded and {refused} refused")
        assert decoded and refused


if __name__ == "__main__":
    assert Path(j2k.__file__).resolve() == module
    print(f"Testing {module} on Python {sys.version}, NumPy {numpy.__version__}", flush=True)
    checks = unittest.defaultTestLoader.loadTestsFromNames([
        "test_general_decode", "test_source_decode.FacadeParity", "test_source_file_decode.FacadeParity"
    ])
    result = unittest.TextTestRunner().run(checks)
    if not result.testsRun or result.skipped or not result.wasSuccessful():
        sys.exit("General decoder controls did not all run and pass")
    fuzz()
