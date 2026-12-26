# Part 2 visual masking

Status: decoded, from raw J2K and HTJ2K codestreams with an irreversible
wavelet transform. See [evidence](#evidence) for the mask tested with
other readers.

With ISO/IEC 15444-2:2023 Annex E an encoder compresses the range of each
wavelet coefficient by an amount that depends on the coefficients coded before
it, so that one step quantises busy areas more coarsely than smooth ones. A VMS
marker segment (A.3.2, PDF pages 35–36) gives the parameters.
`crates/emuella-j2k-codestream/src/part2/visual_masking.rs` finds the marker
segment that applies to a tile-component, and evaluates the equations.
`general_part1/masking_stage.rs` walks the sub-bands with them, between the
inverse quantisation and the wavelet synthesis.

## What is decoded

- VMS marker segments in the main header and in tile-part headers. The segment
  of one component goes before that of all components, and either in a tile
  before both in the main header.
- Every field: the first masked resolution level, neighbourhoods that respect
  the code-block boundaries or cross them, window widths from 0 to 8, the
  number of retained bit-planes, and both exponents.
- Classic, HT and mixed code-blocks, regions of interest, quality layers,
  reduced resolutions, tiles and regions.
- Any combination with the other decoded Part 2 extensions. The quantiser, the
  trellis reconstruction and the deadzone adjustment come first, precinct by
  precinct; the component and point transforms take what the synthesis gives.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. A request for codestream components is served as it is
under Part 1. `CodestreamInfo::part2` describes the VMS marker segments. A
region has the samples that the whole image has there, on any number of
threads.

## Refused by name

| Case | Reason |
|---|---|
| A masked tile-component with a reversible transform | Equation E-4 gives a real number, reversible synthesis takes integers, and no rule turns one into the other. Each rounding would give other samples. The informative E.6 (page 71) speaks of irreversible filters alone |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| A CAP marker segment, unless it declares no part but 2 and 15 | The general path admits no other capability declaration |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input:

- an exponent α of zero in a marker segment that masks something, since its
  inverse does not exist;
- a coefficient that leaves the range of the arithmetic, which is that of the
  synthesis;
- the lengths, reserved values and repetitions that the
  [header parser](part2-signalling.md#what-fails-closed) rejects.

A marker segment whose first masked level is above every level of a
tile-component masks nothing, and neither of the first two rules applies to it.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023. |φ| is the number of
coefficients in a neighbourhood.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| A coefficient without neighbours, such as the first of a sub-band, or any with a window width of zero | E-4 (page 70) divides an empty sum by a \|φ\| of zero | The factor is one | An empty neighbourhood masks nothing. An encoder cannot use another value without a rule for it |
| β of zero | Zero coefficients are raised to the power zero | Each neighbour, zero or not, counts one | E.5 (page 71) says that a β of zero leaves the point-wise part alone, which needs a factor that no neighbour changes. The other reading, zero for a zero neighbour, would make the factor vary with the zeros around a coefficient |
| The magnitude that E-5 truncates | ⌊\|z\| / Δ⌋ of the dequantised coefficient | Taken literally, with the reconstruction offset and any deadzone adjustment in z | An offset below one step never reaches the next index. With a deadzone adjustment the quotient can differ from the index by one, for the encoder and the decoder alike |
| Trellis coded quantisation | E.6 (page 71) allows the combination and says no more | z is the coefficient that D.4 reconstructs, full or approximate, and Δ the step of its sub-band | E-5 is stated for z and not for the index |
| The bit-planes that E-5 keeps | The most significant `bits_retained` of the magnitude bits of the sub-band | Those of M_b, without the bit-planes that a region of interest adds. A count of M_b or more keeps all | Region scaling is undone before the inverse quantisation, so z has no such planes |
| R_I in the constant of E-4 | The bit depth of the reconstructed samples of the component, as SIZ gives it | That of SIZ, also where CBD gives the decoded components other depths | The clause names SIZ, and masking acts before the component transform |
| Exponents above one | The informative E.2 and E.5 speak of values from 0 to 1 | Accepted | The fields hold them and the equations are defined |
| Range of the first masked level (Table A.24, page 36) | The bit pattern ends at 16 and the text at 32 | 0 to 32 | Part 1 allows 32 decomposition levels |
| Component index of VMS (page 36) | The prose names the region of interest, and two ranges in the table have misprinted ends | The component to which the marker segment applies, as wide as the other component indices | The fields and Lvms admit nothing else |

The length of VMS is in
[Part 2 signalling](part2-signalling.md#readings-of-the-text).

## Bounds

A masked tile holds a second plane beside the coefficients of each masked
component. Both count toward the limit on a tile and on the tiles decoded at
once. A coefficient of zero stays zero and costs no more than a copy. Every
other one adds at most 144 neighbours and takes two powers, and the walk of a
tile-component stays on one thread, since each coefficient depends on those
before it. The limits, cancellation and errors of the general path apply.
Where neighbourhoods cross code-block boundaries, a region decodes the whole
sub-bands of its tiles.

Release builds on one host that was busy with other work gave these figures for
one component of 2,048 by 2,048 samples, without decomposition, on one thread.
They are from single local runs and are not a performance contract.

| Codestream | Without masking | Masked |
|---|---|---|
| Noise in 4.5 MB | 0.42 s | 0.78 s, for window widths from 1 to 8 |
| A few coefficients in each row, in 4 KB | 0.044 s | 0.050 to 0.054 s |
| No coefficient, in 94 bytes | 0.010 s | 0.011 to 0.014 s |

A codestream without Part 2 signalling takes no work beyond the check for it.

## Evidence

Streams are built in this repository. One neighbourhood is worked by hand from
the equations. A second implementation in the tests, which sums each
neighbourhood by itself, checks every field, code-blocks off the origin,
deadzones, precinct steps, trellis coding and regions of interest. The test
encoder masks before it quantises, and images come back within the error of
their quantisation with tiles, HT code-blocks, colour, arbitrary
decompositions, other kernels, and Annex J and K transforms. Tests also cover
the precedence, the first masked level, reductions, fewer quality layers, each
rejection, and altered headers.

The C ABI and the Python binding decode one codestream that uses this extension
and must match the Rust facade. The `general_part1_decode` fuzz target decodes
Part 2 codestreams through the facade.

In the [Part 2 comparison](part2-qualification.md) FFmpeg returned the
unmasked values for both classic and HT blocks, as did OpenJPH for HT.
No optional corpus codestream uses this extension.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.3.2 (PDF pages 35–36) and Annex E
(pages 68–71). ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: B.7, E.1 and H.1.
