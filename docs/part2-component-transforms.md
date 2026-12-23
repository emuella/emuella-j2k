# Part 2 component transforms

Status: the array-based decorrelation transform of ISO/IEC 15444-2:2021
Annex J is decoded, irreversible and reversible, from raw J2K and HTJ2K
codestreams. It is implemented from the text and self-checked: no independent
decoder or reference image has confirmed it yet.

A codestream may code components that are not those of its image. The decoder
reconstructs the *codestream components* as Part 1 or Part 15 describes, then
makes the *image components* from them in stages. CBD gives the number and
depths of the image components, MCT the arrays, MCC the component collections
of a stage, and MCO the order of the stages (A.3.6 to A.3.9, PDF pages 40–46).
`crates/emuella-j2k-codestream/src/part2/component_transform.rs` resolves these
segments for each tile and evaluates the stages.

A tile with stages has no DC level shift: the offsets of its arrays take the
place of the Part 1 shift (J.2, page 130). A tile whose MCO names no stage keeps
that shift (J.2.1, page 131).

## Supported

- One collection or many in a stage, and one stage or many, with intermediate
  components that a later stage reads.
- Irreversible decorrelation (Equation J-2) with any number of inputs and
  outputs, and reversible decorrelation (Equations J-4 to J-6), both with or
  without offsets.
- Null arrays, null offsets and null components, including null image
  components.
- Arrays, collections and orders in the first header of a tile, which take
  precedence over the main header's one by one, and tiles whose MCO names no
  stage.
- 5-3 and 9-7 components, which may differ between components and tiles, and
  classic, HT and mixed code-blocks.
- Image components of 1 to 32 bits, signed or unsigned, on any tile grid,
  origin and sampling that the general path admits.

## What callers see

Every request for image components is served by the
[general Part 1 path](general-part1-decode.md): `decode`, `decode_into`,
`decode_partial` and `decode_partial_into`, the description of each,
`SourceDecoder`, `Part1SourceIndex` and prepared requests, the C ABI and the
Python binding. Component indices, counts, depths and descriptors are those of
the image components, regions and tiles select positions of the image, and a
reduced resolution transforms the reduced codestream components.
`DecodeShape::codestream_components` counts image components too.
`inspect` reports `SupportStatus::Supported` when the general path admits the
codestream, and otherwise the refusal.

`DecodeMode::Rendered` gives one image component as greyscale and three as RGB,
as it does for other raw codestreams, and refuses other counts.

A request decodes every codestream component that shares the sampling of one it
selects, because a stage may read any of them.

## Refused by name

| Case | Reason |
|---|---|
| Dependency transform (J.3.1.2) with an array, and wavelet-based transforms (J.3.2) | Not implemented. A null dependency array only adds its offsets, and is decoded |
| A CAP marker segment beside component transforms, unless it declares HTJ2K | The general path admits no other capability declaration |
| Another Part 2 extension beside the component transform | Not implemented; the refusal names the other extension |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |
| Requests for codestream components (`ComponentDomain::Codestream`) | The samples before the stages have no public description |
| `decode_rendered_partial` and `decode_rendered_partial_into` | These take the presentation of a container |
| Image components above 32 bits | The limit of the general path |
| More than 4 Mi tile-components, counting the components that CBD declares where they outnumber those of the codestream | Fails when the codestream is opened; see [Bounds](#bounds) |
| A request above 2^38 multiply-adds and sample moves | Fails before any packet is decoded |
| Transforms that take more than 64 MiB to describe, or more than 8 MiB of working storage for each thread | See [Bounds](#bounds) |
| The cases that the next section marks as refused | The text does not settle the samples |

Segments that contradict each other are invalid input. These are the rules
that need Annex J and that the header parser leaves to this decoder:

- the element count of an array: one for each pair of an output and an input of
  an irreversible decorrelation, one more row than there are components for a
  reversible one, and one offset for each output (pages 137–139);
- integer elements, and divisors that are powers of two, in a reversible
  decorrelation (page 139);
- a component index beyond those that a stage has available or that the next
  stage or CBD declares, and an available component that no collection reads
  (J.2.2 and J.2.3, pages 132–136);
- inputs of one collection with different sampling factors;
- a missing array, collection, CBD or MCO, and elements that are not finite.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2021.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Sum of a reversible step (Equation J-5, page 138) | The printed sum includes the component that the step adjusts | That component is left out | Equation J-4, Figure J.7 and the forward Equation J-8 leave it out, and with a positive divisor a step that included it would cancel the component |
| Rounding of a reversible step | Half of the divisor's magnitude is added before the floor in Equations J-5 and J-8; the arithmetic of the informative example (O.3.2, pages 393–396) subtracts it in its first forward step | The equations | The equations invert each other, and the arithmetic of the example does not agree with either. Decoding the example's transformed samples by the equations restores two of its three components and leaves the third one away, exactly the difference that the example's rounding makes |
| Sign of a reversible divisor (page 139) | One element is listed both as positive and as a magnitude | The last row alone may divide by the negative of a power of two | Equations J-5 and J-8 use its sign |
| Null irreversible array of a collection that is not square (page 137) | Defines the elements by row and column without a shape | Ones on the diagonal: outputs beyond the inputs are zero or their offset, inputs beyond the outputs are dropped | The definition holds for any shape |
| Null offsets of a dependency transform (J.3.1.2) | Printed as one | Zero | The other transforms, the prose on absent offsets and A.3.8 agree on zero |
| Clipping | Not stated for image components | Real samples are rounded to the nearest integer, ties to even, and every sample is clipped to its CBD depth, at the end alone | The general path treats Part 1 samples so. Intermediate components are neither rounded nor clipped, since SIZ and CBD give them no depth |
| A tile whose COD selects no transform although stages apply | Not stated | Refused | Using or ignoring the stages gives different samples |
| A tile without stages where CBD differs from SIZ | Not stated how the codestream components take the CBD depths | Refused | Widening, scaling and clipping give different samples |
| Reversible transform of 9-7 components | Only integers are defined | Refused | The rounding before it is not given |
| Sampling of a null image component, or of one that tiles make from differently sampled components | CBD gives none | The sampling that all codestream components share; refused when they differ | Its dimensions would be a guess |

## Bounds

Opening a codestream resolves its marker segments into a plan for each tile. An
array is converted once however many collections and tiles name it, and tiles
without segments of their own share one plan. MCO may repeat a stage and tiles
may override it, so the plans can still be much larger than the segments. Their
storage is charged to one limit of 64 MiB for the codestream before it is
allocated, and a codestream that needs more is refused. The converted arrays are
not part of that limit, since they stay proportional to the MCT segments.

The stages run over short runs of samples. A thread holds one run of every
component before and after a stage, in integers, real numbers or both as the
stages need. It also gathers one run of every input of a collection with a
reversible array or an irreversible array or offsets, with room for the largest
of each kind, and one run of sums for the reversible arrays. All of it together
is at most 2^20 samples of eight bytes (8 MiB) for each thread: the run, of at
most 1,024 samples, shortens as the components and inputs grow. A codestream
that would need more even with runs of 16 samples is refused when it is opened.
J.2.3.1 (page 135) does not settle whether one collection may name an input
twice, so repeated inputs are accepted, and each one counts towards the limit.

A decode visits every image component in every tile, even where a tile holds no
sample of it. The general path's limit of 4 Mi tile-components therefore counts
whichever is larger, the components of the codestream or those that CBD
declares.

Reversible sums are evaluated in 64 bits when the samples allow it and in 128
bits otherwise, and a sample beyond 2^61 is refused instead of wrapped.
Cancellation and the time limit are checked before each run.

A codestream whose Rsiz does not declare component transforms takes no work
beyond that check.

## Evidence

Streams are built in this repository from project-chosen matrices. Tests
compare decoded samples with values worked by hand and with the plain
arithmetic of the test applied to a decode of the same coded components without
Part 2 signalling. A test inverts reversible arrays with forward steps written
separately from Equations J-7 to J-10. Others cover stages, null components,
null arrays, depths and clipping, tile overrides, regions, tiles, reduced
resolutions, layers, selections, thread counts, each refusal and rejection, and
truncated and altered headers. The arrays of the informative example in O.3.2
were also decoded locally, with the outcome in the table above.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

What remains unproved: agreement with an independent implementation, and the
optional codestreams `mct1.j2k`, `mct2.j2k` and `mct3o.j2k`
([optional corpus verification](testing.md#optional-corpus-verification)), which
no test decodes yet.

## References

ISO/IEC 15444-2:2021, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.3.6 to A.3.9 (PDF pages 40–46),
Annex J.1 to J.3.1 (pages 130–144) and O.3.2 (pages 393–396). ISO/IEC
15444-1:2024, retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`:
G.1.
