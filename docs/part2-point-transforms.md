# Part 2 non-linear point transforms

Status: the three transforms of ISO/IEC 15444-2:2023 Annex K, a gamma curve, a
look-up table and the conversion of binary complement to sign-magnitude, are
decoded from raw J2K and HTJ2K codestreams. The [Part 2 comparison](part2-qualification.md)
found agreement on reversible signed conversion. It did not establish
agreement on gamma curves or tables. See [evidence](#evidence) for the
measurements against reference images.

A codestream may store image components after a non-linear curve. NLT marker
segments give the inverse curve and the depth of its results (A.3.10, PDF pages
46–48). The decoder applies it to each sample last of all, after the Part 1
component transform and DC level shift, or after the [Part 2 component
transforms](part2-component-transforms.md) (Figure K.1, page 146), or after a
[variable DC offset](part2-offsets-and-deadzones.md).
`crates/emuella-j2k-codestream/src/part2/point_transform.rs` resolves the
segments and evaluates one sample, `power.rs` beside it is the power function of
the gamma curve, and `general_part1/point_stage.rs` transforms the samples of a
tile. The encoder [writes them](part2-encoding.md#point-transforms) too.

## Supported

- Gamma curves of unsigned components, with any parameters that the marker
  segment can hold.
- Tables of 2 to 8,192 values of up to 32 bits, over the whole input range or a
  part of it, for signed and unsigned components.
- Conversion to sign-magnitude, which leaves samples that are not negative
  alone.
- Segments in the main header and in the first header of a tile, for all
  components or for one. A tile's segments precede those of the main header,
  and in each header a segment for one component precedes one for all. A
  segment of type 0 leaves its component untransformed.
- Decoded components of 1 to 32 bits. A gamma curve or a table may change the
  depth, and a table also the signedness.
- 5-3 and 9-7 components, classic, HT and mixed code-blocks, and Part 1 or Part
  2 component transforms, on any tile grid, origin and sampling that the
  general path admits.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. Component depths and descriptors are those that NLT
gives. A reduced resolution or a quality-layer limit transforms the samples
that it reconstructs, and a request transforms only the components and region
that it selects.

## Refused by name

| Case | Reason |
|---|---|
| A gamma curve whose input or output is signed | The text does not settle its scale; see [Readings](#readings-of-the-text) |
| A tile that gives a component another depth than the main header does | A decoded component has one depth |
| Decoded components above 32 bits | The limit of the general path |
| Requests for codestream components (`ComponentDomain::Codestream`) | The samples before the curve have no public description |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) beside the point transform | Not implemented; the refusal names the other extension |
| A CAP marker segment beside point transforms, unless it declares no part but 2 and 15 | The general path admits no other capability declaration |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input:

- a table that does not end above the input where it starts (Equation K-6, page
  149), or that holds more values than its component can take (page 149);
- a conversion to sign-magnitude that changes the depth or the signedness (page
  150);
- the lengths, reserved values and zero divisors that the
  [header parser](part2-signalling.md#what-fails-closed) rejects.

A segment of the main header that every tile replaces for a component is not
checked against that component.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Scale of a signed component in a gamma curve (Equation K-3, page 148) | Lists signed and unsigned components as two cases, and prints one scale for both | Refused | Clause K.2.1 (page 147) makes the largest value of a component one. That holds for an unsigned component with the printed scale, but a signed one would then stop near one half, and only about half its scale would satisfy the clause. The two scales give different samples, and nothing else in the text decides between them |
| Input of a curve | Reconstructed image components of the depths of CBD or SIZ (K.1.2, pages 146–147); rounding and clipping are not mentioned | The integer samples that the decoder returns without NLT: rounded to the nearest integer, ties to even, and clipped to that depth | Equation K-5 applies to integer data, and a table and the sign-magnitude conversion are defined for that range. With real samples from a 9-7 transform a curve could differ by its slope times the rounding error |
| Result of a curve | Real numbers for the gamma curve and the table; rounding is not stated | Rounded to the nearest integer, ties to even, after the offset of a signed component is taken off, and clipped to the depth of NLT | The general path rounds its other samples so. Another rounding differs by one at most |
| Gamma curve above one | Not stated | Clipped to the largest value | The parameters need not map one to one |
| Gamma threshold (Equation K-2, page 148) | The linear part includes the threshold | As printed | The parts need not meet there |
| Fractions of gamma parameters (Table A.45) | 16 bits after an 8-bit integer | The fraction counts parts of 65,535, so 65,535 makes a whole | It is what the table says; parts of 65,536 would differ by less than one in 65,535 |
| Depth in a segment of type 0 | A depth is present although nothing is transformed | Ignored | A component without a transform keeps its depth (K.1.3, page 147) |

The [signalling readings](part2-signalling.md#readings-of-the-text) cover the
length of NLT and the number of values in a table.

## Bounds

Opening a codestream checks each segment against the components that it
transforms. Nothing is expanded for a tile or a component, so storage follows
the marker segments.

A component of up to 16 bits is transformed through a table of all its values,
of at most 256 KiB, where a tile holds at least that many samples of it. Other
samples are computed one at a time. Tables, linear parts and sign-magnitude
conversion use exact integer arithmetic. The curved part of a gamma transform
uses the codec's own power function, so its results do not depend on the
platform. For the parameters in the tests they lie within 0.50001 of the value
that the platform's power function gives. A tile holds the samples of one
component before and after its transform at the same time, and no more.
Cancellation and the time limit are checked every 4,096 samples.

In a release build on one thread, a transform through a table of all values
took about 7 ns for each sample. Computing each sample took about 16 to 23 ns
with a table of 8,192 values and up to 85 ns with a gamma curve, so an image of
4 million empty samples of 17 bits took 0.35 s. A segment in each of 10,000
tiles of one sample, for one component or for 400, took no measurable time
beside the decode of those tiles.

A codestream whose Rsiz does not declare point transforms takes no work beyond
that check.

## Evidence

Streams are built in this repository from project-chosen parameters. Tests
compare decoded samples with values worked by hand from Equations K-2 to K-9
and with plain arithmetic applied to the samples that were coded. They cover
thresholds, clipping, fractions, ties, values outside a table's interval,
input and output depths up to 32 bits, signed tables, each level of precedence,
Part 1 and Part 2 component transforms before the curve, regions, tiles,
reduced resolutions, layers, selections, thread counts, each refusal and
rejection, and truncated and altered headers. The power function is compared
with that of the platform.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

The [repeatable comparison](part2-qualification.md) omits signed tables.
For sign-magnitude conversion it checks signed HT codestreams with OpenJPH
in both directions, including the ends of the range. It also
isolates an eight-bit irreversible discrepancy seen in the
[earlier survey](part2-encoding.md#evidence).
The optional codestream `nlt1.j2k` codes a gamma curve after the Part 1
irreversible component transform. It has references without error bounds, so the
distance from them is only [measured](testing.md#annex-h-measurements): every
component is within 2 of its reference.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.3.10 (PDF pages 46–48) and Annex
K (pages 146–150).
