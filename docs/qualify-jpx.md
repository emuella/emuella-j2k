# Comparing JPX pictures

Use the [optional probe setup](interop-probes.md) with a clean checkout.
Choose a new output directory under an existing private scratch directory.
The first command needs only Python 3.11 or later. The second builds the CLI
and can also try an authorised local OpenJPEG installation.

```sh
python3 scripts/test-qualify-jpx.py
python3 scripts/qualify_jpx.py "$TMPDIR/jpx" --openjpeg /usr/bin/opj_decompress
```

Omit `--openjpeg` to run just the self-checks. Keep generated files private.
Read `report.json` only for a complete run. Each self-check records input
and JPX hashes, the headers reported by `info --jpx`, and a comparison of
every layer and every composed picture from the CLI against the
[authored sample maps](../scripts/qualify_jpx.py). The sample hashes cover
whole unsigned 8-bit planes in RGB or RGBA order. Each channel has its own
mismatch count, peak absolute error and mean squared error.

All ten files have a 32 × 24 sRGB background and a 16 × 8 patch. The first
six test placement, clipping, cropping, a clockwise turn, a cropped turn
with a flip, and scaling. Scaling uses the nearest sample centre, taking
the earlier sample on a tie. Three files register codestream 2 for colour
and 1 for opacity on the same unit grid. They cover a binary mask, fractional
straight opacity and premultiplied opacity. Composing over the opaque
background rounds to nearest after each layer and gives straight RGBA.

The timed file shows three different pictures for 120, 70 and 150 ms.
The middle overlay disappears before the last, which uses the first
overlay's codestream in another layer. Check the instructions, including
two repeats of the presentation, separately from the pixels of one play.
The CLI gives no presentation timestamps on its image output.

The optional reader is asked for its default image. Its RGB is compared
with both the background and the first composed picture. Matching the
background alone gives no evidence of JPX composition. A first-picture
match covers only the observed RGB, with no claim for playback or alpha
output. Treat differences in filtering or opacity arithmetic as measurements
without a general error bound. A reader failure remains inconclusive.

The [JPX evidence guide](jpx.md#evidence) identifies separate self-checks
for palette mapping and non-unit registration in `jpx/layer/tests.rs`,
NEXT-USE in `jpx/composition/tests.rs`, presentation threads in
`jpx/composition/tests/threads.rs` and fragments in `jpx/write/tests.rs`.
Those features require more than the CLI writer can express here.
