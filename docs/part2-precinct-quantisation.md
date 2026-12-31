# Part 2 precinct-dependent quantisation

Status: decoded from raw J2K and HTJ2K codestreams. See
[evidence](#evidence) for the precinct overrides tested.

Part 1 quantises a sub-band in one way throughout a tile. With ISO/IEC
15444-2:2023 A.3.11 and A.3.12 a codestream can give one precinct of a
resolution level its own steps, guard bits and quantisation style. A QPD marker
segment does so for all components and a QPC for one.
`crates/emuella-j2k-codestream/src/part2/precinct_quantiser.rs` keeps the
marker segments and finds the one that applies when a packet needs it. The
packet reader then takes the count of bit-planes from it, and the general
decoding path the step.

## What is decoded

- QPD and QPC marker segments in the main header and in every tile-part header.
- The precedence of the text: QPC and then QPD of the tile, QCC and then QCD of
  the tile, and the same four of the main header.
- Every quantisation style that Rsiz declares, those with
  [deadzone adjustments](part2-offsets-and-deadzones.md) and
  [trellis coded quantisation](part2-trellis-quantisation.md) included, and
  other styles for a precinct than for the rest of its sub-band.
- The wide SOT marker segment that comes with this capability, for up to 255
  tile-parts in a tile.
- Classic, HT and mixed code-blocks, every progression, and any combination with
  regions of interest, quality layers, the other decoded Part 2 extensions, and
  everything that the general path admits.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too, with their regions, tiles and reduced resolutions. A
request for codestream components is served as it is under Part 1.
`CodestreamInfo::part2` describes the QPD and QPC marker segments.

## Refused by name

| Case | Reason |
|---|---|
| Two tile-part headers of a tile that quantise the same precinct, for one component or for all | The text allows one in each header and does not say which applies |
| More than 255 tile-parts in a tile | A bound of this decoder, whose tile-part numbers are those of Part 1 |
| An SOT marker segment with the length that the text prints | See the [readings](part2-signalling.md#readings-of-the-text) |
| Derived quantisation where [arbitrary decomposition](part2-arbitrary-decomposition.md#refused-by-name) gives no exponent | The same rule as for QCD and QCC |
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input:

- two QPD, or two QPC of a component, for one precinct in a header;
- a marker segment that names a resolution level or a precinct that no
  tile-component of its scope has;
- a marker segment that comes after a packet of the precinct that it quantises;
- steps for fewer sub-bands than the resolution level has, a style that does not
  suit the reversibility of the transform, or a negative magnitude bit-plane
  count before Maxshift.

The last two are checked where a packet that carries code-blocks uses the marker
segment. A fault in one that no such packet uses may stay unreported.
A precinct override can leave a sub-band with zero planes. Its blocks then
follow the [same rule as for QCD and QCC](general-part1-decode.md#scalar-derived-quantisation)
and can carry no magnitude data.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| Derived styles (Table A.12, page 32) | One value, for the lowest sub-band of the tile-component, and Equation E-5 of Part 1. The marker segment indexes one resolution level | The value is that of the lowest sub-band, whichever level the marker segment names. Equation E-5 then gives the exponents of that level | The style is defined so. The other reading, that the value belongs to the level itself, would leave nothing to derive on it |
| Order of the steps | The order of F.2.4 for the level | The order in which QCD lists the sub-bands of that level | One order for both |
| Main-header marker segments under a tile's QCD or QCC | The order of precedence ranks all eight sources | A tile's QCC sets aside the main header's QPC and QPD for its component, and a tile's QCD for all components | The order as printed |
| Marker segments for a precinct that only some tile-components have | Not described | Accepted when at least one tile-component of the scope has it | Components and tiles differ in their number of precincts, and a QPD serves them all |
| Position before the packets | Before any packet of the level and precinct | Judged for the tile-components that use the marker segment | A QPD that a QPC overrides changes nothing there |
| An empty packet of the precinct before the marker segment | Counted as a packet | Accepted | A packet without code-blocks uses no quantisation parameters |

The widths of the level index and of the SOT fields are in
[Part 2 signalling](part2-signalling.md#readings-of-the-text).

## Bounds

The storage follows the bytes of the marker segments: one entry for each, which
is not expanded over tiles, components or precincts. Each packet with
code-blocks looks up its entry once for each sub-band.

Release builds on one host that was busy with other work gave these figures.
They are from single local runs on one thread and are not a performance
contract.

| Codestream | Result |
|---|---|
| 715 KB, 65,025 precincts, each with a QPD | Opened in 0.03 s and decoded in 0.06 s, or 0.02 s without the marker segments, with a peak of 50 MB, or 30 MB without |
| 246 KB, 16,384 components, each with a QPC | Decoded in 0.06 s, or 0.05 s without |
| 1.4 MB, 21 resolution levels in 65,535 quality layers with [arbitrary decomposition](part2-arbitrary-decomposition.md) | Decoded in 0.11 s with a step for each sub-band and 0.23 s with derived steps, or 0.07 s without |
| 4,096 components in 1,024 tiles, each tile with a QPD | Opened in 0.6 s, or 0.3 s without |

A codestream without Part 2 signalling takes no work beyond the check for it.

## Evidence

Streams are built in this repository. The test encoder quantises each precinct
with steps that the test chose, and the expected samples follow from those steps
by the equations of Part 1. Tests cover each level of precedence, each style,
the HL, LH and HH steps, derived steps, wide precinct numbers, reductions,
regions, quality layers, tile-parts with 16-bit numbers, the other decoded
extensions, each rejection, and altered headers and packets.

The C ABI and the Python binding decode one codestream that uses this extension
together with the [early bypass](part2-block-coder.md) and must match the Rust
facade.

The [Part 2 comparison](part2-qualification.md) did not establish agreement
on the QPD and QPC overrides. No optional corpus codestream uses this
extension.

## References

The retrieval is [catalogued as 2021](part2-qualification.md#interpretation).
The pages cited here are from the 2023 edition identified in that text.

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.1 and A.2.2 (PDF page 27), A.2.4
(pages 31–33), A.3.11 and A.3.12 (pages 48–51) and F.2.4 (pages 75–77).
ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`: A.6.4 and E.1.
