# Optional interoperability probes

The [reader survey](testing.md#reading-our-files-with-other-programs) remains
an informal inventory. For a reproducible synthetic comparison, scripts can
use [interop_probe.py](../scripts/interop_probe.py) with Python 3.11 or later
on Linux x86-64 with glibc. The shared controls run without installed peers
or a codec build via `python3 scripts/test-interop-probe.py`.

Use a clean checkout and a private directory outside it. Set `TMPDIR` and
`CARGO_TARGET_DIR` there for temporary files and the
[verified Layer 2 build](testing.md#optional-corpus-verification). Keep the
checkout, cache and installed tools idle. Pick trusted, authorised, dynamically
linked programs by absolute path. Even checking dependencies with
`/usr/bin/ldd` can execute code. Supply expected executable SHA-256 values by
tool name in `pins` when known.

Enter `with Probe(output, tools, pins=pins) as p` with a new output directory
under an existing parent and a dictionary mapping names to executable paths.
Run `p.codec` (the private snapshot) and the declared programs through
`p.run(argv, cwd=p.root)`. Each command runs in the output directory or one
of its children, with a fixed path, C locale and local temporary directory.
Check the return code and captured bytes. A timeout raises
`subprocess.TimeoutExpired` after ten seconds by default.

The private `report.json` contains build and executable identities, linked
library digests, commands, exit status, stream sizes and hashes, and rows
from `p.record(**fields)`. It omits captured output. The helper rechecks
the checkout, cached executable, snapshot and external identities on exit.
Discard incomplete runs. A complete report says only that recording finished
and these identities held. Dynamic loading, backend selection and tool
versions still need separate evidence.

Record the generator, input digest, direction, peer version, requested and
observed operation and result. Distinguish an ignored or unsupported feature
from an unexplained failure. Require a control that would detect substitution.
Check sample domain, dimensions, precision, signedness, component order and
byte extent before calling `compare(expected, actual)` per aligned sequence.
It rejects empty or unequal lengths and returns sample and mismatch counts,
absolute peak error and mean squared error. Reversible comparisons require
exact samples. Report unbounded errors as measurements without a verdict.
Keep private files and third-party output out of published material under the
[provenance rules](../CONTRIBUTING.md#standards-and-implementation-provenance).

## Choose the comparison

| Question | Guide |
| --- | --- |
| Did a decoder apply an extension or merely return the coded components? | [Part 2 markers, component order and sample controls](part2-qualification.md) |
| Did it compose a picture or return the background? | [JPX layers, frames and timing](qualify-jpx.md) |
| Did the HTTP response carry the right packets and reconstruct the requested view? | [JPIP peer pairs and wire observer](jpip-qualification.md) |
| Did the reader reconstruct the full coefficients or stop at an earlier layer? | [HT capacity, multiple sets, mixed coding and precision](ht-interoperability.md) |
| Did the file preserve the native samples and render the channels it described? | [JP2, JPH, opacity and matrix profiles](qualify-presentation.md) |
