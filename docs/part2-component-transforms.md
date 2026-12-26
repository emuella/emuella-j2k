# Part 2 component transforms

Status: the array-based transforms of ISO/IEC 15444-2:2023 Annex J,
decorrelation and dependency, and the wavelet-based transforms are decoded,
irreversible and reversible, from raw J2K and HTJ2K codestreams. See
[evidence](#evidence) for the independent comparisons and measurements
against reference images.

A codestream may code components that are not those of its image. The decoder
reconstructs the *codestream components* as Part 1 or Part 15 describes, then
makes the *image components* from them in stages. CBD gives the number and
depths of the image components, MCT the arrays, MCC the component collections
of a stage, and MCO the order of the stages (A.3.6 to A.3.9, PDF pages 40–46).
`crates/emuella-j2k-codestream/src/part2/component_transform.rs` resolves these
segments for each tile and evaluates the stages. Beside it, `lifting.rs` holds
the reversible array-based transforms, `wavelet.rs` the wavelet-based ones, and
`selection.rs` the choice of what a request needs.

A tile with stages has no DC level shift: the offsets of its arrays take the
place of the Part 1 shift (J.2, page 130). A tile whose MCO names no stage keeps
that shift (J.2.1, page 131).

The general encoder [writes the irreversible decorrelation](part2-encoding.md#component-stages)
and none of the others.

## Supported

- One collection or many in a stage, and one stage or many, with intermediate
  components that a later stage reads.
- Irreversible decorrelation (Equation J-2) with any number of inputs and
  outputs, and reversible decorrelation (Equations J-4 to J-6), both with or
  without offsets.
- Irreversible dependency transforms (Equations J-11 and J-12) and reversible
  ones (Equations J-14 and J-15), with or without offsets.
- Wavelet-based transforms (J.3.2) along the components of a collection, with
  the 9-7 or the 5-3 kernel of Part 1 or a
  [symmetric kernel](part2-symmetric-kernels.md) that ATK defines, up to 32
  levels, any component coordinate offset (Omcc), and offsets.
- Both kinds of transform in the stages of one tile, where its COD selects both.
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

A request decodes only the codestream components that its image components
need. The stages are followed backwards from the selected components: an output
of a matrix needs the inputs that its row weighs with a non-zero element, a
component of a dependency transform needs those before it that its row weighs,
with theirs in turn, and an output of a wavelet needs the coefficients within
reach of the filters. Each tile decodes what its own stages need. A null
component needs none, so a request for null components alone decodes no
code-block. Packet headers of the needed tiles are still parsed whole.

## Refused by name

| Case | Reason |
|---|---|
| Wavelet-based transforms with a kernel that is not whole-sample symmetric | [Refused by design](part2-signalling.md#refused-by-design) |
| A CAP marker segment beside component transforms, unless it declares no part but 2 and 15 | The general path admits no other capability declaration |
| Another Part 2 extension beside the component transform, except the [non-linear point transforms](part2-point-transforms.md), [variable scalar quantisation and precinct lengths](part2-offsets-and-deadzones.md), [trellis coded quantisation](part2-trellis-quantisation.md), [arbitrary decomposition](part2-arbitrary-decomposition.md), [symmetric kernels](part2-symmetric-kernels.md), [precinct-dependent quantisation](part2-precinct-quantisation.md), the [early bypass](part2-block-coder.md), and [visual masking](part2-visual-masking.md) | Not implemented; the refusal names the other extension |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |
| Requests for codestream components (`ComponentDomain::Codestream`) | The samples before the stages have no public description |
| Image components above 32 bits | The limit of the general path |
| More than 4 Mi tile-components, counting the components that CBD declares where they outnumber those of the codestream | Fails when the codestream is opened; see [Bounds](#bounds) |
| A request above 2^38 multiply-adds and sample moves | Fails before any packet is decoded |
| Transforms that take more than 64 MiB to describe, or more than 8 MiB of working storage for each thread | See [Bounds](#bounds) |
| The cases that the next section marks as refused | The text does not settle the samples |

Segments that contradict each other are invalid input. These are the rules
that need Annex J and that the header parser leaves to this decoder:

- the element count of an array: one for each pair of an output and an input of
  an irreversible decorrelation, one more row than there are components for a
  reversible one, and one offset for each output (pages 137–139). A dependency
  array has, for each component after the first, one element for each earlier
  component, and a divisor after them when it is reversible (pages 141–143);
- integer elements and offsets in a reversible transform, and divisors that are
  powers of two, which are positive in a dependency transform (pages 139 and
  143);
- a component index beyond those that a stage has available or that the next
  stage or CBD declares, and an available component that no collection reads
  (J.2.2 and J.2.3, pages 132–136);
- inputs of one collection with different sampling factors;
- a missing array, collection, CBD or MCO, and elements that are not finite.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Sum of a reversible step (Equation J-5, page 138) | The printed sum includes the component that the step adjusts | That component is left out | Equation J-4, Figure J.7 and the forward Equation J-8 leave it out, and with a positive divisor a step that included it would cancel the component |
| Rounding of a reversible step | Half of the divisor's magnitude is added before the floor in Equations J-5 and J-8; the arithmetic of the informative example (O.3.2, pages 393–396) subtracts it in its first forward step | The equations | The equations invert each other, and the arithmetic of the example does not agree with either. Decoding the example's transformed samples by the equations restores two of its three components and leaves the third one away, exactly the difference that the example's rounding makes |
| Sign of a reversible divisor (page 139) | One element is listed both as positive and as a magnitude | The last row alone may divide by the negative of a power of two | Equations J-5 and J-8 use its sign |
| Null irreversible array of a collection that is not square (page 137) | Defines the elements by row and column without a shape | Ones on the diagonal: outputs beyond the inputs are zero or their offset, inputs beyond the outputs are dropped | The definition holds for any shape |
| Null offsets of a dependency transform (J.3.1.2) | Printed as one | Zero | The other transforms, the prose on absent offsets and A.3.8 agree on zero |
| Forward reversible dependency (Equation J-16, page 143) | Two of its lines add the prediction that decoding adds as well, and a third takes the prediction from another component than the one it codes | Equation J-14, as printed | Equation J-16 is informative. The irreversible forward Equation J-13 and the arithmetic of the example in O.3.3 (pages 396–397) subtract the prediction |
| Outputs of a wavelet-based transform (page 144) | The last equation gives an output the coordinate along the components as its row in the image | At each position of the image, output `j` of a collection is the sample at coordinate `j` + Omcc | The sentences before it transform the samples of one position |
| Offsets of a wavelet-based transform (page 144) | Said to apply to the input components, but after the inverse transform | Added to the outputs of the inverse transform. A 5-3 transform needs integer offsets, and others are invalid | The inputs are not used after the inverse transform, and the 5-3 transform defines integers alone |
| One component at a level of a wavelet | Refers to Part 1 | It is kept at an even coordinate and halved at an odd one (15444-1 F.3.6), rounded down for the 5-3 kernel as elsewhere on the general path | The rule belongs to the one-dimensional synthesis that J.3.2 applies |
| Integer inputs of a 9-7 wavelet | Not stated | Used as real numbers | The kernel is irreversible, and rounding comes only at the end |
| Stages whose kind COD does not select (Table A.8, page 29) | COD selects array-based transforms, wavelet-based ones or both; a stage of the other kind is not mentioned | Refused | Using, ignoring or rejecting the stage are all possible. A collection without an array or offsets only moves components and fits either kind |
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
stages need. It also gathers one run of every input of a collection with an
array, a wavelet or irreversible offsets, with room for the largest reversible
and the largest irreversible one, and one run of sums for the reversible ones.
All of it together is at most 2^20 samples of eight bytes (8 MiB) for each
thread: the run, of at most 1,024 samples, shortens as the components and inputs
grow. A codestream that would need more even with runs of 16 samples is refused
when it is opened.
J.2.3.1 (page 135) does not settle whether one collection may name an input
twice, so repeated inputs are accepted, and each one counts towards the limit.

What a request needs of each plan is found once, before any tile, in time
proportional to the plan. The selected components are grouped by their sampling
then, so that a tile visits each group once, with the parts of its stages that
belong to the group. The limit of 2^38 operations counts one for each array
element and lifting neighbour that the request needs, one for each component
moved, and the storage that a tile clears. A thread joins a tile only where it
has at least as many samples to transform as storage to clear.

In a release build on one thread, 3,200 components that all differ in their
sampling, in 256 tiles and 15 stages (0.9 MB), decoded in 3.5 s. A stream of
8,000 intermediate components made from one, in 10,000 tiles of 256 samples
(0.2 MB), took 12 s, most of it matrix arithmetic. The transforms ran at about
0.1 to 0.5 ns for each counted operation, and up to 5 ns where a tile holds a
single sample; peak memory followed the decoded planes.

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
Part 2 signalling. Tests invert reversible arrays with forward steps written
separately from Equations J-7 to J-10 and J-13. Every output of both Part 1
kernels and of kernels that ATK defines is compared, for 1 to 19 components and a range of levels and
coordinates, with a plain recursive synthesis written from 15444-1 F.3 and
15444-2 G.2, whole
and with only its own inputs present. Tests count the code-blocks that a
request decodes against those of the components it should need. Others cover
stages, null components, null arrays, depths and clipping, tile overrides,
regions, tiles, reduced resolutions, layers, selections, thread counts, each
refusal and rejection, and truncated and altered headers. The arrays of the
informative example in O.3.2 were also decoded locally, with the outcome in the
table above, and the arrays of the example in O.3.3 restored the samples that
its arithmetic starts from, irreversibly after rounding and reversibly.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

The [Part 2 comparison](part2-qualification.md) did not establish agreement
on the two-stage permutation, dependency or wavelet cases. The OpenJPEG
matrix request wrote no Part 2 stages.

The optional codestreams `mct1.j2k`, `mct2.j2k` and `mct3o.j2k` have references
without error bounds, so the distance from them is only
[measured](testing.md#annex-h-measurements). Every component of all three is
within 1 of its reference. The order of the `mct1` and `mct2` references, a sort
of their file names that ignores punctuation, was inferred from this decoder's
samples. Those two therefore show that each component is close to a reference of
its own, and not that the components are in the right order.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.3.6 to A.3.9 (PDF pages 40–46),
Table A.8 (page 29), Annex J.1 to J.3.2 (pages 130–145), and O.3.2 and O.3.3
(pages 393–397). ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: F.3 and G.1.
