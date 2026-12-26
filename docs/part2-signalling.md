# Part 2 signalling

Status: the headers of every extension are parsed and inspected. Raw codestreams
decode when they use only the extensions of [Decoded](#decoded). Those of
[Not decoded](#not-decoded) are refused by name.

A codestream that uses ISO/IEC 15444-2 sets bit 15 of Rsiz. The parser in
`crates/emuella-j2k-codestream/src/part2.rs` then reads every header of the
codestream and types all of Annex A: the capability bits of Rsiz, `Ccap^2`,
the marker segments DCO, VMS, DFS, ADS, ATK, CBD, MCT, MCC, MCO, NLT, QPD, QPC
and RLT, and the values that Part 2 adds to SOT, COD, COC, QCD, QCC, RGN and
POC. A codestream whose Rsiz leaves bit 15 clear takes no new work beyond that
check, and a Part 2 marker in it stays an unknown marker.

## Decoded

These extensions of ISO/IEC 15444-2:2023 decode from raw J2K and HTJ2K
codestreams, alone and together. Annex H of ISO/IEC 15444-4 has four
codestreams that use the first two. The [Part 2 comparison](part2-qualification.md)
checks individual extensions with synthetic codestreams. Each document
lists the cases of its extension that are refused by name, the readings
of the text, and the evidence.

| Extension | Text | Signalled by | Document |
|---|---|---|---|
| Multiple component transforms: array-based, dependency and wavelet-based | Annex J | Rsiz bit 8; CBD, MCT, MCC and MCO | [Component transforms](part2-component-transforms.md#refused-by-name) |
| Non-linear point transforms: gamma, lookup table and binary complement | Annex K | Rsiz bit 9; NLT | [Point transforms](part2-point-transforms.md#refused-by-name) |
| Variable DC offset | Annex B | Rsiz bit 0; DCO | [Offsets and deadzones](part2-offsets-and-deadzones.md#refused-by-name) |
| Variable scalar quantisation | Annex C | Rsiz bit 1; styles of QCD and QCC | [Offsets and deadzones](part2-offsets-and-deadzones.md#refused-by-name) |
| Precinct lengths | A.3.14 | RLT alone | [Offsets and deadzones](part2-offsets-and-deadzones.md#refused-by-name) |
| Trellis coded quantisation | Annex D | Rsiz bit 2; styles of QCD and QCC | [Trellis coded quantisation](part2-trellis-quantisation.md#refused-by-name) |
| Visual masking | Annex E | Rsiz bit 3; VMS | [Visual masking](part2-visual-masking.md#refused-by-name) |
| Arbitrary decomposition | Annex F | Rsiz bit 5; DFS, ADS and the levels of COD and COC | [Arbitrary decomposition](part2-arbitrary-decomposition.md#refused-by-name) |
| Whole-sample symmetric kernels | Annex G | Rsiz bit 7; ATK and the transform of COD and COC | [Symmetric kernels](part2-symmetric-kernels.md#refused-by-name) |
| Precinct-dependent quantisation, with 16-bit tile-part numbers in SOT | A.2.2, A.3.11 and A.3.12 | Rsiz bit 11; QPD, QPC and SOT | [Precinct-dependent quantisation](part2-precinct-quantisation.md#refused-by-name) |
| Block coder extensions: the start of the arithmetic coding bypass | Annex P | `Ccap^2` bit 15; SXcod of COD | [Bypass start](part2-block-coder.md#refused-by-name) |

## Not decoded

Each of these is parsed, described by `inspect` and refused by its name on
every decode route.

| Extension | Text | Signalled by | What decoding it would take |
|---|---|---|---|
| Arbitrary transformation kernels | Annex H | Rsiz bit 6; ATK | [Refused by design](#refused-by-design) |
| Single sample overlap, between blocks and between tiles | I.3 | Rsiz bit 4; the overlap field of COD and COC | [Refused by design](#refused-by-design) |
| Code-block anchor points | I.2 | Scod of COD | [Refused by design](#refused-by-design) |
| Regions of interest of a signalled shape | Annex L | Rsiz bit 10; RGN | [Refused by design](#refused-by-design) |
| Position-resolution level-component-layer progression | Table A.7bis (page 29) and I.2.6 (page 120) | `Ccap^2` bit 14; progression order 5 of COD and POC | A sixth packet order with position outermost and the resolution level before the component, in the packet sequence, in POC volumes and in their bounds. The text requires XRsiz and YRsiz to be powers of two for it, as for the other two orders that Part 1 so limits. No planned work owns it |
| Reserved capabilities | Table A.2 (page 27) | Rsiz bits 12 and 13 | Nothing: the text gives them no meaning |

Two limits hold for every extension. JP2 and JPH files that hold a codestream
using one are refused, since they declare Part 1 or Part 15 codestreams. A
[JPX file](jpx.md) may hold one, and a caller takes its codestreams or its
compositing layers one by one to decode.

The general encoder writes some of these extensions:
[Part 2 encoding](part2-encoding.md) says which.

## What callers see

`inspect` accepts a raw J2K or HTJ2K codestream that uses extensions. It
reports `SupportStatus::Unsupported` unless the codestream can be decoded, names
every extension in use, and fills `CodestreamInfo::part2`: the extensions that
Rsiz declares, those that the headers use, and a description of up to 1,024
marker segments with their true count. `Metadata::image` describes the decoded image. Its component count
and depths come from CBD and the main-header NLT when they apply
(J.2.1, PDF pages 131–132, and K.1.2, pages 146–147), and it is absent when the
components differ in depth or signedness.

Decoding, partial decoding, source indexing and prepared requests refuse a
codestream that uses an extension of [Not decoded](#not-decoded), with
`J2kError::Unsupported` and `UnsupportedFeature::MarkerSegment`. The detail names
the first such extension in the order of `Part2Extension`. The refusal precedes
any packet work and leaves caller storage unwritten.

A codestream can declare an extension and not use it. Such a codestream keeps
the route that it had. A Part 1 codestream decodes when it otherwise has the
structure of an algorithmic baseline profile, and is refused by the declared
extension's name when it does not. An HTJ2K codestream decodes within the limits
of the native HTJ2K routes, and is refused by the limit that it passes and not
by the extension's name. Source indexing refuses it by that name. A refusal by the
name of an extension that is only declared says so, and says what would decode
instead: the extension may be one that decodes where it is used, so its name
alone would mislead.

JP2 and JPH files that hold a codestream using an extension are refused by the
extension's name at inspection.

## Refused by design

Four extensions have no decoder by decision: regions of interest of a signalled
shape (Annex L), arbitrary transformation kernels that are not whole-sample
symmetric (Annex H), and the single sample overlap transform and code-block
anchors of Annex I.

## What fails closed

- A marker segment whose extension Rsiz does not declare is invalid input,
  except RLT, which no Rsiz bit covers.
- Lengths, reserved values, repeated or misplaced segments, incomplete series
  and references to absent arrays, collections, kernels or decomposition
  styles are invalid input.
- Non-zero TNsot values that differ between the tile-parts of a tile are invalid
  input, as in Part 1. So is an RLT index whose total differs from the size of
  the marker segments that it describes.
- Allocation is bounded by the bytes present in each segment, and the walk by
  the source-index limits when the caller supplies a source.

These checks concern signalling. Rules that need the transform itself belong to
the decoder of each extension: the element counts of Annex J to the
[component transforms](part2-component-transforms.md#refused-by-name), the
tables and depths of Annex K to the
[point transforms](part2-point-transforms.md#refused-by-name), the values of
DC offsets and the sum of precinct lengths to
[offsets and deadzones](part2-offsets-and-deadzones.md#refused-by-name), the
precinct count and the structure strings to the
[arbitrary decomposition](part2-arbitrary-decomposition.md#refused-by-name), the
normalisation of a kernel to the
[symmetric kernels](part2-symmetric-kernels.md#refused-by-name), and the place
and precincts of QPD and QPC to
[precinct-dependent quantisation](part2-precinct-quantisation.md#refused-by-name).
The exponents of VMS belong to
[visual masking](part2-visual-masking.md#refused-by-name).
Nothing checks that the RGN styles of main and tile-part headers agree (A.2.5),
since that matters only to the regions of interest that are refused.

## Readings of the text

The canonical text misprints or omits some field definitions. Each row gives
the reading in use. Page numbers are PDF pages.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| COD component transform (Table A.8, page 28) | Part 2 replaces the Part 1 values when Rsiz declares component transforms | Values that Part 1 reserves are accepted under Rsiz bit 8 and refused as reserved without it | Settles [issue 261](https://github.com/emuella/emuella-j2k/issues/261): ISO/IEC 15444-1 Table A.17 governs only codestreams without that capability |
| Lsot with 16-bit TPsot and TNsot (A.2.2, page 27) | The table keeps 10 | 12 | The two wider fields need two more bytes; a segment of length 10 is refused by name |
| SSO overlap field | 16 bits in Tables A.7 and A.11, 8 bits in the prose of page 28 | 16 bits | A COD or a COC that fits only 8 bits is refused by name |
| COC anchor and block coder fields (pages 28–30, 51) | Tables A.11bis and A.49 mention SPcoc and COC beside COD; the syntax and Table A.5 define the fields for COD only | Scoc keeps its Part 1 definition and COC has no SXcod | No COC layout holds the fields; a COC that sets the block coder bit under its `Ccap^2` capability is refused by name |
| RLT progression (page 52) | Bars two orders from every COD, COC and POC of the tile | Only the orders in force count: any POC before any COD, a tile's own before the main header's (ISO/IEC 15444-1 A.6.6, page 54) | An order that never applies cannot separate a precinct's packets; the literal reading also refuses a tile whose COD a POC overrides |
| Lvms (page 35) | 9 in Table A.22, 7 in the prose | 9 | The listed fields occupy 9 bytes |
| Sdfs (pages 36–37) | Table A.25 gives 16 bits and indices 0 to 15. Equation A-2 allows 8 bits | Read compact indices 1 to 127 and [unambiguous wide indices](#dfs-index-width) 1 to 15 | Table A.9 lets COD and COC name indices 1 to 127. Neither width has clear precedence |
| DFS placement | A.3.3 allows the main header only, Table A.19 also tile-parts | Main header only | The clause that defines the segment governs |
| ADS strings (pages 37–38) | Fields are padded to bytes; Equation A-3 rounds their sum | Each string is padded | A segment that fits only the equation is refused by name |
| Lcbd (pages 40–41) | Equation A-5 prints one condition twice and names Lmct | 5 bytes when one depth serves all components, otherwise 4 plus one for each | The only assignment that matches the listed fields |
| Lnlt (pages 46–48) | Least value 12 in Table A.41, 6 by Equation A-7 | 6 | The gamma form has 12 bytes and the sign-magnitude form 6 |
| NLT table size | The point count field and the length equation differ by one | The table holds one value more than the field | Consistent with the equation |
| PLqpd and PLqpc (pages 48–51) | 16 bits in Tables A.47 and A.48, 8 bits by Equations A-8 and A-10 | 8 bits | The length equations count one byte |
| Crgn width | 16 bits in the Part 2 table, 8 bits in Part 1 below 257 components | The segment length decides | The 16-bit form counts as Annex L use |
| Reserved Crgn range | Starts at 16394 | Starts at 16384 | Csiz stops at 16384 |
| RLT (pages 51–52) | Names a PPH marker segment | PPT | No PPH marker exists |
| Total of an RLT index (Table A.51, page 52) | The number of bytes in all the later RLT marker segments of the header | Each counts with its marker | Part 1 (A.1) defines a marker segment as the marker and what follows it. The other reading, the sum of the Lrlt values, is two bytes less for each and is rejected |
| CEpoc of zero | Defined for 8 bits | 256 for 8 bits, 16384 for 16 | Each is the count that the field cannot hold |
| Tables A.33, A.35 and A.39 | Some bits have no meaning | They must be zero | Fails closed |

Two codestream-wide rules follow from Table A.2 (page 27). Rsiz bits 12 and 13
must be zero, so either one is refused by name as a reserved capability. Rsiz
cannot declare a variable DC offset together with component transforms.

### DFS index width

The reviewed retrieval is catalogued as 2021. Its cover and foreword (PDF
pages 1 and 3) identify the third edition, ISO/IEC 15444-2:2023, which replaces
2021. The reviewed material contained no separate 2021 text and no correction
resolving the conflict in A.3.3 (Figure A.3, Equation A-2 and Table A.25,
PDF pages 36–37).
The following is Emuella's compatibility policy.

Each DFS segment stands alone. After the length, a non-zero first byte must
be a compact index. A wide index in the table's range must start with zero.
In either layout one byte after the index counts the splits, and the segment
must end after exactly enough bytes to hold them, four splits per byte.

A leading zero can also fit a compact definition of index zero. For example,
after that zero, a 5 followed by a 1 and one packed byte could describe five
splits in compact form or one split for wide index 5. COD and COC cannot
select zero (Table A.9, page 30), but a header can contain unused definitions.
The reader therefore refuses overlapping lengths by name, even when a coding
style names the wide index. It also refuses a wide zero by name. Other
out-of-range indices and malformed lengths are invalid. Both widths share
the same index space and the same main-header placement rule.

## Evidence

Tests build every header in this repository
(`crates/emuella-j2k-codestream/src/part2_fixture.rs`). They cover each marker
segment and extended field, one stream for each extension on every decode route,
truncation at every byte, wrong lengths, and byte mutation. The
`codestream_marker_parser` fuzz target drives the same parser. Its first run, on
24 December 2026, started from 17 streams of these tests, at least one for each
extension, with inputs of up to 2,048 bytes. Three processes with different
seeds made 204.6 million executions in 15 minutes each, without a crash, a hang
or an allocation past the limits of the fuzzer. In the same time the
`general_part1_decode` target, which decodes Part 2 codestreams through the
facade, made 15.8 million from six masked codestreams with the same result.

The Layer 2 inspection journey reads `mct1.j2k`, `mct2.j2k`, `mct3o.j2k` and
`nlt1.j2k`
([optional corpus verification](testing.md#optional-corpus-verification)).
It proves that their headers parse, and nothing about their pixels. The
evidence for decoding is with
[Part 2 component transforms](part2-component-transforms.md#evidence),
[Part 2 point transforms](part2-point-transforms.md#evidence),
[Part 2 offsets and deadzones](part2-offsets-and-deadzones.md#evidence),
[Part 2 trellis coded quantisation](part2-trellis-quantisation.md#evidence),
[Part 2 arbitrary decomposition](part2-arbitrary-decomposition.md#evidence),
[Part 2 symmetric kernels](part2-symmetric-kernels.md#evidence),
[Part 2 precinct-dependent quantisation](part2-precinct-quantisation.md#evidence),
[Part 2 bypass start](part2-block-coder.md#evidence) and
[Part 2 visual masking](part2-visual-masking.md#evidence).

## References

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: Annex A (PDF pages 27–52), J.2.1
(pages 131–132) and K.1.2 (pages 146–147). ISO/IEC 15444-1:2024, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`: A.5.1 and A.6.
