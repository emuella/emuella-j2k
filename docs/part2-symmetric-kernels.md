# Part 2 symmetric kernels

Status: decoded, from raw J2K and HTJ2K codestreams. Self-checked only: no
independent decoder or reference image has confirmed these samples.

Part 1 has two wavelet transforms, the reversible 5-3 and the irreversible 9-7.
With ISO/IEC 15444-2:2021 Annex G a codestream can describe its own, as lifting
steps with a filter that is symmetric about its middle sample. An ATK marker
segment holds the steps, and COD and COC name it by index where Part 1 gives the
transform. `crates/emuella-j2k-codestream/src/part2/kernel.rs` checks each
kernel and gives each tile-component its own. The general decoding path, in
`general_part1/kernel_synthesis.rs`, then uses the kernel in place of the 5-3 or
the 9-7 filter. The encoder [writes](part2-encoding.md#kernels) such codestreams
too.

## What is decoded

- Reversible and irreversible whole-sample symmetric kernels, with ATK marker
  segments in the main header and in first tile-part headers, and any order of
  the even and odd steps.
- Every number format of an ATK marker segment: integers of 8 and 16 bits, and
  floating-point numbers of 32, 64 and 128 bits.
- Kernels that differ between the components of a tile and between tiles, beside
  components that use a transform of Part 1.
- The wavelet-based
  [component transforms](part2-component-transforms.md) with such a kernel.
- Classic, HT and mixed code-blocks, every progression, one to 32 levels, and
  the quantisation styles that suit the reversibility of the kernel.
- The Part 1 component transforms: RCT with a reversible kernel and ICT with an
  irreversible one.
- Any combination with regions of interest, quality layers, the other decoded
  Part 2 extensions, and everything that the general path admits.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too, with their regions, tiles and reduced resolutions. A
request for codestream components is served as it is under Part 1.

A region or a selected tile gives the same samples as the whole image does.
The decoder reads only the tiles that the region touches, but it synthesises
each of them whole.

`WaveletTransform` has only the two transforms of Part 1. A coding style that
names a kernel reports the one of the same reversibility, and so do messages
about quantisation. `CodestreamInfo::part2` describes the ATK marker segments.

## Refused by name

| Case | Reason |
|---|---|
| A kernel that is not whole-sample symmetric (Annex H) | [Refused by design](part2-signalling.md#refused-by-design) |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| A kernel in use with more than 64 lifting steps and coefficients together | A bound of this decoder, since each one costs work for each sample |
| A reversible kernel in use whose numbers, as integers over one power of two, need more than 30 bits for the coefficients of a step or 61 for its rounding residue | The sums of a step would not be certain to fit 64 bits |
| A kernel in use with a finite 128-bit number that is too large for 64-bit floating point | Its arithmetic is in 64 bits |
| A reversible tile-component whose samples leave 32 bits during synthesis | The samples would wrap |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |
| `decode_rendered_partial` and `decode_rendered_partial_into` | Not implemented for a codestream that needs Part 2; `decode` renders the whole image |

These are invalid input:

- an index that no applicable header defines;
- a filter category that Rsiz does not declare;
- a kernel in use that does not satisfy the normalisation of G.2.1, has a
  scaling factor of zero, or has a number that is not finite;
- a reversible kernel with quantisation steps, or an irreversible one without;
- a synthesis with an irreversible kernel that gives a sample which is not
  finite.

A kernel that no tile-component or component collection uses may break the rules
for kernels in use.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2021.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| Normalisation (G.2.1, pages 96–97) | An equation that the coefficients of every compliant codestream satisfy, without a tolerance | Invalid input beyond a tolerance: 1 part in 10^9 for a reversible kernel, and 1 part in 1,024 of the scaling factor for an irreversible one | Signalled numbers are rounded, so few irreversible kernels satisfy it exactly. Decoding others anyway would accept what the clause excludes |
| Kernels of the main header in a tile (A.3.5, pages 38–40) | ATK may appear in the main header and in tile-part headers. The precedence is not described for a coding style that the tile inherits | An index means the tile's definition if it has one, or else the main header's, wherever the coding style that names it stands | Tile-part segments come before those of the main header in Part 1. The other reading would bind the index where the style stands |
| A main-header style whose index only tiles define | Not described | Accepted when each tile that uses the style defines the index | Each tile-component has one definition then |
| A definition in a tile with another reversibility than the main header's | Not described | Accepted when the quantisation of the tile-component suits it | The same rule as for a tile's own style |
| Numbers of a reversible kernel (A.3.5, page 39, and Equation G-2, page 98) | They may be signalled in any format, fractions included | Fractions are put over a common power of two, which joins the divisor. The sum is exact and rounded down once | The equation has one floor. Rounding the coefficients first would change them |
| Numbers of 128 bits | No arithmetic is prescribed | An irreversible kernel rounds them to 64 bits. A reversible one must be exact in 64 bits | The arithmetic of the 9-7 transform is not prescribed either |
| A lone sample at an odd coordinate with a reversible kernel (G.2.2.1, page 97) | Halved, without rounding | Rounded down, as for the 5-3 transform | An encoder doubles the sample, so a valid codestream has no remainder |
| Signals shorter than the filter (G.2.2.2, page 98) | The extension of Part 1 is used, whose tables of lengths are for the filters of Part 1 | Applied for any distance, folding as often as needed | Equation F-4 of Part 1 holds for every distance |
| Component transform value 1 (Table A.8, page 29) | The RCT with a reversible transform, the ICT with an irreversible one | By the reversibility of the kernel | The table states it by reversibility |
| Gains of the sub-bands | Annex G gives none of its own | Those of Part 1 (Table E.1) | The normalisation gives the filters the gains of those of Part 1 |
| Kernel of a component collection (J.3.2, pages 144–145) | An index as in COD | The same precedence, by the tile in which the stage applies | One rule for all uses of an index |

ATK fields whose widths the text gives in two ways are in
[Part 2 signalling](part2-signalling.md#readings-of-the-text).

## Bounds

ATK marker segments are read once for each header. A tile resolves its kernels
in time that depends on the styles of its own header and not on the number of
components, since a small codestream can hold thousands of both. The work of a
kernel for each sample grows with its steps and coefficients, so 64 of them is
the most that one may have. In a component transform each of them counts towards
the [limit on operations](part2-component-transforms.md#bounds).

These tile-components take a separate synthesis, which covers the whole
tile-component and checks reversible arithmetic for overflow.

Release builds on one host that was busy with other work gave these figures.
They are from single local runs on one thread and are not a performance
contract. The kernels are at the bound of 64: two steps, of 1 and 61
coefficients.

| Codestream | Result |
|---|---|
| 0.7 KB, one 8192 × 8192 component without data, 32 levels | Decoded in 3.4 s with a reversible kernel and 2.5 s with an irreversible one. The transforms of Part 1 took 3.4 s and 3.6 s; the peak was 325 MB with each |
| 90 KB, 10,000 components of 64 × 64 samples without data, one collection of 32 levels | Decoded in 2.1 s, or 0.3 s with the 5-3 transform, with a peak of 265 MB |
| 4.3 MB, 4,096 components in 1,024 tiles, each tile with its own ATK marker segment | Opened in 0.4 s, with a peak of 11 MB |
| 72 KB, 16,384 components in 256 such tiles | Opened in 0.4 s, with a peak of 11 MB |

With busy samples, three components of 1536 × 1024 samples took as long with a
kernel of two steps of one coefficient as with the transforms of Part 1. With
the kernels at the bound they took 2.8 times as long reversibly and 1.2 times
irreversibly. Reversible kernels raised the peak by up to 60%, since the 5-3
transform does not always hold whole tile-components.

A codestream whose coding styles name no ATK marker segment takes no work beyond
the check for one.

## Evidence

Streams are built in this repository from kernels that the project chose. The
test encoder applies the forward steps of a kernel to whole planes with its own
code. Tests also compare each line with a plain evaluation of the equations of
G.2, one sample at a time, for signals of 1 to 40 samples at both parities, and
with short lines worked by hand. The filters of Part 1, written as ATK marker
segments, must decode to the samples that Part 1 gives.

The tests cover every number format, steps that start with either parity, long
filters on short signals, tiles, subsampled components, levels, precincts,
regions, reductions, quality layers, thread counts, each level of precedence,
the other decoded extensions, each rejection, and altered headers and packets.
The example kernels of G.4 (pages 101–102) were checked locally against the
normalisation in use, and all satisfy it.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

What remains unproved is agreement with an independent implementation: no
optional corpus codestream uses this extension. The installed OpenJPH 0.32, run
on codestreams that this project [encoded](part2-encoding.md#evidence), takes the
lifting steps in the order of the ATK marker segment. This project starts with
the last of them, as G.2.2.2 (page 98) does. With the steps written in the
opposite order four such kernels came back exactly or within the steps.

## References

ISO/IEC 15444-2:2021, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.1 (PDF page 27), A.2.3 (pages
28–30), A.3.5 (pages 38–40), Annex G (pages 96–102) and J.3.2 (pages 144–145).
ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: E.1 and Annex F.
