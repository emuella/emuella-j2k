# Part 2 DC offsets, deadzone adjustments and precinct lengths

Status: the variable DC offsets of ISO/IEC 15444-2:2023 Annex B and the
variable scalar quantisation of Annex C are decoded from raw J2K and HTJ2K
codestreams, and codestreams that carry the precinct lengths of A.3.14 are
decoded. See [evidence](#evidence) for the settings tested.

- A DCO marker segment gives each codestream component an offset that takes
  the place of the Part 1 DC level shift (A.3.1, PDF pages 34–35, and B.2, page
  53). `crates/emuella-j2k-codestream/src/part2/dc_offset.rs` resolves the
  segments and `general_part1/offset_stage.rs` applies them.
- The extended QCD and QCC styles pair each quantisation step with an
  adjustment of the deadzone (A.2.4, pages 31–33, and Annex C, pages 55–56).
  `part2/quantiser.rs` resolves them, and `general_part1.rs` applies them where
  it dequantises a code-block.
- RLT marker segments let a reader find a precinct without parsing the packets
  before it (pages 51–52). The decoder parses every packet of a tile that it
  decodes, so it needs none of them. `part2/precinct_length.rs` checks that they
  add up.

The encoder [writes](part2-encoding.md) offsets and deadzones, and no precinct
lengths.

## Supported

- DC offsets of each type that the segment can hold, for signed and unsigned
  components of 1 to 32 bits and for 5-3 and 9-7 components. The offset follows
  the inverse Part 1 component transform.
- Derived and expounded deadzone adjustments, with the QCD and QCC precedence
  of Part 1, and beside segments of a Part 1 or a
  [trellis](part2-trellis-quantisation.md) style.
- Any combination of these with one another, with the
  [point transforms](part2-point-transforms.md), which take the samples that the
  offsets give, and with everything that the general path admits. The
  [component transforms](part2-component-transforms.md) of Annex J may follow
  adjusted dequantisation, but the text excludes them beside a DC offset.

A DCO segment of a tile replaces that of the main header, for every component.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. Component depths and signedness stay those of SIZ. A
reduced resolution or a quality-layer limit offsets the samples that it
reconstructs.

## Refused by name

| Case | Reason |
|---|---|
| Requests for codestream components (`ComponentDomain::Codestream`) of a codestream with DC offsets | The samples before the offset have no public description |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| A CAP marker segment, unless it declares no part but 2 and 15 | The general path admits no other capability declaration |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input:

- a DC offset that is infinite or not a number;
- an extended quantisation style with the 5-3 transform, since Annex C is for
  irreversible filters only (page 55);
- a tile whose precinct lengths do not add up to its packet data;
- the lengths, reserved values and combinations that the
  [header parser](part2-signalling.md#what-fails-closed) rejects.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Deadzone of a negative index (Equation C-3, page 55) | Subtracts the adjustment from an index of either sign | The adjustment reduces the magnitude of an index of either sign | C.1 (page 55) defines a deadzone that is symmetric about zero, and the quantiser of Equation C-4 (page 55) gives a negative coefficient the index of its magnitude with the sign put back. As printed, the equation would move negative coefficients the wrong way by twice the adjustment, and return some outside the interval that they were quantised from |
| Reconstruction parameter r in Equation C-3 (page 55) | Left to the decoder | The midpoint that the 9-7 path uses for Part 1 | The same choice makes an adjustment of zero equal to Part 1, as C.1 requires |
| Components that a DCO segment covers (B.2, page 53) | Every component; without a segment, Part 1 Annex G applies | The offset replaces the Part 1 level shift of unsigned components, and is added to signed components, which have none in Part 1 | The text introduces the offset for both. Adding it to the Part 1 level shift as well would leave the informative default (B.3) no purpose |
| Default offset (Equation B-2, page 53, informative) | Two to the power of the Ssiz field | Not used by the decoder | It is the Part 1 level shift only if Ssiz holds the depth less one and no sign bit, as in Part 1 |
| Rounding and clipping (note of B.2, page 53) | Allowed, not specified | The sum is rounded to the nearest integer, ties to even, and clipped to the depth of the component | The general path rounds its other samples so. Another rounding differs by one at most |
| Fractional offsets with the 5-3 transform | Integers are recommended | Accepted, and rounded in the same way | A recommendation does not make the segment invalid |
| Least length of a DCO segment (A.3.1, pages 34–35) | Table A.20 gives 5, and Equation A-1 gives 4 for one component with an 8-bit offset | The length that the equation gives | Only the equation follows from the fields of the segment. Holding to the table would refuse the smallest segment that the text defines |
| Precinct lengths against packet data (A.3.14, pages 51–52) | The segments together give the length of every precinct of the tile | Their sum must equal the packet data of the tile | Fails closed. Each length on its own is not compared with its precinct |

The [signalling readings](part2-signalling.md#readings-of-the-text) cover the
progressions that RLT bars.

## Bounds

Nothing is expanded for a tile or a component: offsets, adjustments and
precinct lengths take storage in proportion to their marker segments. The
offsets are applied while a component is packed, so they need no plane of their
own, and cancellation and the time limit are checked every 4,096 samples.

Offsets beyond 2^42 in magnitude are applied as 2^42, which already takes a
sample of any depth to an end of its range. Large integers are added apart
from the fractions, so a large offset or sample does not coarsen the rounding.
The two fractions are added in 64-bit floating point, which can lose bits below
2^-52 of their sum.

In a release build on one thread, an offset added 3 to 5 ns for each sample to
the decode of an image of 4 million empty samples. An adjustment of every
sub-band took no measurable time on that image and about 5% on a busy one. A
DCO segment in each of 10,000 tiles of one sample added about 2 µs for each
tile, precinct lengths in each about as much, and a main-header offset for
10,000 components no measurable time.

A codestream whose Rsiz does not signal Part 2 takes no work beyond that check.

## Evidence

Streams are built in this repository from project-chosen parameters. Tests
compare decoded samples with values worked by hand from Equations B-1 and C-1
to C-3, and with the reconstruction of indices that a plain statement of the
quantiser of Equation C-4 gives. They cover ties, clipping, offsets far
outside the range, both signs, adjustments at both ends of their range, each
style, the sub-band order, each level of precedence, both block coders, depths
that decode through 32-bit and 64-bit floating point, Maxshift, layers, regions,
reduced resolutions, thread counts, other transforms beside them, each
rejection, and altered headers. An offset equal to the Part 1 level shift,
adjustments of zero and precinct lengths each leave a decode as it was.

The C ABI and the Python binding decode one codestream with all three and must
match the Rust facade.

In the [Part 2 comparison](part2-qualification.md) OpenJPEG returned the
ordinary level-shift and scalar-quantisation control values on the offset
and deadzone cases respectively. That comparison did not test precinct
lengths. No optional corpus codestream uses these extensions.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.4 (PDF pages 31–33), A.3.1
(pages 34–35), A.3.14 (pages 51–52), Annex B (pages 53–54) and Annex C (pages
55–56). ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: A.6.4, A.6.5, E.1 and G.1.
