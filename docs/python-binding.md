# Python binding

Status: experimental and unpublished. The `emuella_j2k` extension module is
built from `crates/emuella-j2k-python`; no package or wheel is published, and
its Python surface carries no compatibility promise before the first release.

The binding is an adapter over the [Rust facade](rust-api.md). It calls the
facade's in-memory operations and adds no codec behaviour: admission, sample
values, descriptors and refusals are the facade's. The module also keeps the
earlier `Htj2kCodec` class and `version()` function unchanged.

## Decoding

`Decoder(data)` takes the whole input as `bytes`: a raw Part 1 or HTJ2K
codestream, which may use the
[Part 2 component transforms](part2-component-transforms.md),
[point transforms](part2-point-transforms.md),
[DC offsets, deadzone adjustments and precinct
lengths](part2-offsets-and-deadzones.md),
[trellis coded quantisation](part2-trellis-quantisation.md),
[arbitrary decomposition](part2-arbitrary-decomposition.md),
[symmetric kernels](part2-symmetric-kernels.md),
[precinct-dependent quantisation](part2-precinct-quantisation.md), the
[early bypass](part2-block-coder.md), and
[visual masking](part2-visual-masking.md), or a JP2 or JPH
file. It copies the data and inspects it once.
Damaged or truncated input fails closed with a typed exception, usually
`InvalidInputError`, there or at the first request that reaches the damage.
Each request then runs on that copy without
holding the global interpreter lock, so several threads may share one decoder.

```python
import emuella_j2k

decoder = emuella_j2k.Decoder(open("image.jp2", "rb").read())
print(decoder.info["format"], decoder.info["support"])

components = decoder.decode(region=(16, 8, 64, 32), reduce=1)
rendered = decoder.decode(mode="rendered")
red = rendered.planes[0]  # a numpy array of shape (height, width)
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `info` | `inspect` | dictionary of format, support status, image, codestream kind and container boxes |
| `rendered_shape()` | `decode_shape` | dictionary describing the whole-image rendered output |
| `describe(**request)` | `decode_partial_info` and `decode_partial_component_info` | dictionary of the window, colour model and component descriptors |
| `decode(**request)` | `decode_partial`, `decode` or `decode_rendered_partial` | `DecodedImage` |

`describe` answers component-mode requests only. For a rendered request it
first raises the facade's own refusal, if any, and otherwise raises
`UnsupportedError` with feature `"component_layout"`, because the facade
describes rendered components only after decoding them.

### Requests

Requests take keyword arguments only:

| Argument | Default | Meaning |
| --- | --- | --- |
| `mode` | `"components"` | `"components"` for native codestream components, or `"rendered"` for the presentation the facade admits |
| `region` | `None` | `(x, y, width, height)` on the full-resolution reference grid, relative to the image origin |
| `tile` | `None` | `(tile_x, tile_y)` of one tile |
| `reduce` | `0` | resolution levels to discard |
| `components` | `None` (all) | source component indices, in output order |
| `max_quality_layers` | `None` (all) | a positive leading-layer limit |
| `component_domain` | `"image"` | `"image"` or `"codestream"` component indices |
| `max_threads` | `None` (the facade's default budget) | the facade's thread limit, honoured exactly |
| `max_output_samples` | `None` | the facade's output-sample limit |

Component mode calls `decode_partial`. Rendered mode calls `decode` for the
whole image and `decode_rendered_partial` for a region, tile or reduction; a
whole-image rendered request must use the image component domain. The facade
validates every other combination and refuses it with a typed exception.

### Results

`DecodedImage` has `width`, `height` and `color_model` for the decoded window,
`components`, a list of component descriptor dictionaries in output order, and
`planes`, a tuple holding one C-contiguous two-dimensional numpy array per
output component. Each array has shape `(height, width)` from its descriptor
and owns its samples.

The array type holds the stored precision rounded up to 8, 16 or 32 bits with
the component's signedness: `uint8`, `int8`, `uint16`, `int16`, `uint32` or
`int32`. A 20-bit signed component, for example, decodes to `int32` with its
values sign-extended. Each descriptor's `dtype` key names that type.

Colour models are `"grayscale"`, `"rgb"`, `"rgba"`, `"rgba_premultiplied"`,
`"ycbcr"` and `"unknown"`. `decode` needs numpy at run time; inspection,
descriptions and refusals do not. The package metadata does not yet declare
numpy as a dependency.

## Exceptions

Every refusal raises a subclass of `emuella_j2k.J2kError`, itself an
`Exception`. The binding maps the facade's error variants generically:

| Exception | Facade `J2kError` variants |
| --- | --- |
| `InvalidArgumentError` | `InvalidParameter`, `BufferTooSmall`, and invalid `mode` or `component_domain` strings |
| `InvalidInputError` | `InvalidInput`, `TruncatedInput` |
| `UnsupportedError` | `Unsupported` |
| `SourceError` | `Source` |
| `ResourceLimitError` | `LimitExceeded` |
| `InternalError` | `InternalInvariant` and any other variant |

`UnsupportedError.feature` names the refused category: `"input_format"`,
`"output_format"`, `"container_box"`, `"marker_segment"`,
`"progression_order"`, `"wavelet_transform"`, `"entropy_coder"`,
`"color_model"`, `"component_layout"`, `"partial_decode_mode"`,
`"incremental_input"` or `"other"`. Rendering a JPH file with any-ICC colour
(`METH` 3), for example, raises `UnsupportedError` with feature
`"color_model"`.
Wrong Python types, such as a `str` input or a region of three values, raise
`TypeError` or `ValueError` before reaching the facade.

## Boundaries

The binding decodes from memory only: it offers no positioned-source decoder,
caller-owned output, cancellation, allocation callbacks or encoding changes.

## Tests

`sh scripts/check-python-binding.sh`, part of the canonical gate, builds the
extension, runs the `python_binding_fixtures` example of
`emuella-j2k-test-support` and runs
`crates/emuella-j2k-python/tests/test_general_decode.py`. The example writes
the project-authored general-path and container inputs that the C ABI tests
also use, with the facade's inspection, descriptions, refusals and packed
planes. The tests require the binding to answer every request as the facade
does and to return arrays equal to the facade's planes, and check damaged
input and invalid requests. Without numpy the array comparisons are skipped
and the script says so; set `PYTHON` to choose the interpreter.
