# Part 2 trellis coded quantisation

Status: decoded from raw J2K and HTJ2K codestreams. See
[evidence](#evidence) for comparisons with scalar reconstruction.

Trellis coded quantisation (ISO/IEC 15444-2:2023 Annex D) codes each
coefficient with one of two quantisers whose values interleave. Which one
depends on the parities of the indices before it in the code-block, so a
decoder that follows them recovers a step of half the signalled size without
any extra signalling. `crates/emuella-j2k-codestream/src/part2/quantiser.rs`
finds the quantiser of each sub-band, `part2/trellis.rs` reconstructs a
code-block, and the general decoding path applies both as it dequantises. The
encoder [writes](part2-encoding.md#trellis-coded-quantisation) such codestreams
too.

## What is decoded

- The derived and expounded trellis styles of the QCD and QCC marker segments
  (A.2.4), with classic, HT and mixed code-blocks.
- The *full* reconstruction of D.4.1 for a code-block whose every bit-plane is
  decoded, and the *approximate* one of D.4.2 for any other.
- Both beside sub-bands, components and tiles that use a Part 1 style or the
  [deadzone adjustments](part2-offsets-and-deadzones.md) of Annex C. The
  quantiser comes from the marker segment that supplies the step size, in the
  order of precedence of Part 1.
- Any combination with regions of interest, quality layers, the other decoded
  Part 2 extensions, and everything that the general path admits.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. The quantiser changes no component, so a request for
codestream components is served as it is under Part 1.

A quality-layer limit that leaves out the last coding passes of a code-block
switches that code-block to the approximate reconstruction. Its error is then
that of the signalled step or worse, as it is for a Part 1 codestream at that
limit.

## Refused by name

| Case | Reason |
|---|---|
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| A trellis style with the 5-3 transform | Annex D quantises the coefficients of irreversible transforms |
| A CAP marker segment, unless it declares no part but 2 and 15 | The general path admits no other capability declaration |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

A trellis style that Rsiz does not signal, or whose steps do not fit the
marker segment or the decomposition levels, is invalid input.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| Reconstruction parameter r of the full reconstruction (Table D.3, page 61) | Left to the decoder. The suggested value for indices of magnitude one and two has a misplaced comma | 0.125 of the step of Equation D-1 | 1.25 would carry the smallest values past zero to the other sign, and 0.25 needs a changed digit as well. Between those two the samples differ by an eighth of a step at most. The text requires no value, so either one conforms |
| Signs of the smallest indices (Table D.3, page 61) | Two conditional assignments, the second of which undoes the first if they run in turn | The indices 1 and -1 of the second union quantiser stand for each other | Table D.2 (page 60) describes the same exchange in the quantiser. Run in turn, the assignments would give both indices one value, and leave the other value without an index |
| Labels of the quantisers (Figures D.1 and D.2, pages 57–58) | One label of Figure D.1 and several of Figure D.2 repeat or skip an index | Consecutive indices, each of which names one value | The values are printed in full, and the other labels of Figure D.1 give the same indices |
| Approximate values of negative indices (Table D.6, page 63) | Adds the same term to an index of either sign, with r to the power of a power of two | The term is r times two to the number of missing bit-planes, and moves an index of either sign away from zero | Equation E-8 of Part 1 (E.1.1.2), which the table names, has both, and D.4.2 (page 62) says that the two reconstructions correspond |
| Reconstruction parameter r of the approximate reconstruction (Table D.6, page 63) | Left to the decoder, as in Part 1 | The midpoint that the 9-7 path uses for Part 1 | The approximate reconstruction is then that of Part 1 with the last bit of the index taken as zero |
| When to reconstruct in full (D.4, page 60) | Not when the cleanup pass of the last bit-plane of the code-block sequence is missing | Decided for each code-block: in full if its decoded coding passes end with that cleanup pass, and approximately otherwise | Each code-block is a sequence of its own (D.2, page 58). Without that pass some parities are unknown, and with them every later state |
| Scan of an HT code-block (D.2, page 58) | The scan of Part 1 D.1 | The same scan, whichever block coder coded the indices | The trellis runs outside the block coder. ISO/IEC 15444-15 (page 11, note 2) states that HT code-blocks are compatible with the capabilities of Part 2 |

The transitions of Tables D.1 and D.5 agree with each other. The decoder
computes them as a shift register of three parities.

## Bounds

The trellis is walked in place over the coefficients of one code-block, so it
takes no storage of its own. A full reconstruction gives no magnitude larger
than the Part 1 quantiser gives the same index, and neither does an
approximate one, so the limits that keep 32-bit floating point exact enough
hold as they stand.

In a release build on one processor, an image of a million busy samples took
1 to 3% longer to decode with the trellis than without it when its code-blocks
were classic, and about 5% longer when they were HT. An image of 4 million
empty samples took the same time, and one of 10,000 one-sample tiles about 5%
longer. No case took more memory.

A codestream whose Rsiz does not signal Part 2 takes no work beyond that check.

## Evidence

Streams are built in this repository from project-chosen parameters. Tests
compare decoded samples with values worked by hand from the equations, and
with a second walk of the trellis that is written for the tests in another
form. The steps of those streams are coarse, so that one wrong state shows in
the samples. The tests cover every state and transition, code-blocks cut by tiles
and regions, both block coders, Maxshift, thread counts, every quality-layer
limit around the last bit-plane, codestreams that lack that bit-plane, each
level of precedence, components that decode through 32-bit and 64-bit floating
point, reduced resolutions, other transforms beside the trellis, each
rejection, and altered headers.

A quantiser written for the tests searches the trellis for the best indices.
On uniform noise its mean squared error, after the decoder's reconstruction, is
about one decibel below that of a scalar quantiser of the signalled step. A
trellis with other connections or signs would lose that gain.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

In the [Part 2 comparison](part2-qualification.md) OpenJPEG returned the
same values as scalar reconstruction of the indices for classic and HT
blocks. This does not establish agreement on full trellis reconstruction.
No optional corpus codestream uses this extension.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.4 (PDF pages 31–33) and Annex D
(pages 57–63). ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: A.6.4, A.6.5, D.1, D.3 and E.1.
