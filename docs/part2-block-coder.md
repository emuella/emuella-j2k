# Part 2 bypass start

Status: decoded, from raw J2K codestreams and the classic code-blocks of raw
HTJ2K codestreams, and [encoded](part2-encoding.md#bypass-start) by the general
encoder. See [evidence](#evidence) for the bypass settings tested.

With selective arithmetic coding bypass, Part 1 writes the significance and
refinement passes of a code-block raw from its fifth significant bit-plane. With
ISO/IEC 15444-2:2023 Annex P a codestream can start that at the second, third
or fourth instead. A COD marker segment gives the start in its SXcod field.
`crates/emuella-j2k-codestream/src/part2/block_coder.rs` finds the start of each
tile. Packet headers and the block decoder of `emuella-j2k-tier1` then take the
first raw pass from it.

## What is decoded

- The four starts, in the main header and in tile-part headers.
- Each start with every combination of the code-block styles of Part 1.
- Any combination with regions of interest, quality layers, packed packet
  headers, the other decoded Part 2 extensions, and everything that the general
  path admits.
- Classic Part 1 codestreams, whose CAP marker segment then declares Part 2
  alone, and HTJ2K codestreams.

The start matters only to code-blocks that use the bypass. Without that style,
and in HT code-blocks, the field has no effect.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. A request for codestream components is served as it is
under Part 1. `CodestreamInfo::part2` names the first raw bit-plane in the
description of a COD marker segment.

## Refused by name

| Case | Reason |
|---|---|
| A COC that sets the bit of the block coder extensions | [No layout gives it the field](part2-signalling.md#readings-of-the-text) |
| A CAP marker segment that declares a part other than 2 and 15 | The general path admits no other capability declaration |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input: an SXcod with a reserved bit, and one without the CAP
marker segment that declares the extension.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| Style bit that turns the bypass on (P.2, page 403, and Table A.11bis, page 30) | P.2 names bit 0 of Scod or Scoc, and the table bit 0 of SPcod or SPcoc | Bit 0 of the code-block style in SPcod or SPcoc | Bit 0 of Scod and Scoc says whether precinct sizes follow, and has nothing to do with the block coder |
| Components with a COC | COC has no SXcod | The SXcod of the COD that applies to the tile serves all its components. The COC decides whether a component uses the bypass | The field stands in COD alone. The other reading, the start of Part 1 for every component with a COC, would need a rule that the text does not state |
| A tile whose COD has no SXcod, under a main-header COD that has one | Not described | The start of Part 1 | A tile's COD replaces the whole main-header COD, as in Part 1 |

## Bounds

Each COD marker segment is read once, and the storage is one byte for each tile
that has its own. The packet reader and the block decoder do the same work as
for the bypass of Part 1, with another first pass. A codestream without Part 2
signalling takes no work beyond the check for it.

## Evidence

Streams are built in this repository. The test encoder writes raw passes from
the bit-plane that the test selects. One code-block, of the samples 11 and −3,
is worked by hand from the pass order of the text, so the encoder is not the
only witness for its reading. Block tests decode every start with every
combination of styles through each decoder of `emuella-j2k-tier1`. Codestream
tests cover the inheritance rules above, each rejection, and altered headers
and packets. The codestreams of the general encoder come back through this path
too, for each start, every combination of styles, and components of 1 to 27 bits.

The C ABI and the Python binding decode one codestream that uses this extension
together with
[precinct-dependent quantisation](part2-precinct-quantisation.md) and must match
the Rust facade.

In the [Part 2 comparison](part2-qualification.md), OpenJPEG read the mixed
baseline with the usual bypass start exactly. None of the readers in that
comparison returned the expected samples for the earlier start. No optional
corpus codestream uses this extension.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.3 (PDF pages 28–30), A.3.13
(page 51) and Annex P (pages 402–403). ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: D.6.
