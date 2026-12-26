# Part 2 arbitrary decomposition

Status: decoded from raw J2K and HTJ2K codestreams. The
[independent comparison](#evidence) includes an exact result for a wide DFS
index selected by COC in an HT codestream.

Part 1 splits a tile-component into four at each decomposition level and
splits the low part again. With ISO/IEC 15444-2:2023 Annex F a level can split
one direction alone, and can go on to split its high parts into as many as
three sub-levels. A DFS marker segment gives the first split of each level,
and an ADS marker segment gives the sub-levels. COD and COC name either one by
index in place of the number of levels.
`crates/emuella-j2k-codestream/src/part2/decomposition.rs` resolves them to
the list of sub-bands of each tile-component. The general decoding path plans
packets, dequantises and synthesises from that list. The encoder
[writes](part2-encoding.md#decompositions) such codestreams too.

## What is decoded

- DFS marker segments of the main header with 8-bit indices 1 to 127 or
  16-bit indices 1 to 15 where the segment length rules out the compact form.
  The widths may differ between segments. ADS marker segments may appear in
  the main header and in first tile-part headers.
- One to 32 levels, each with one to three sub-levels, in any structure that
  the strings can describe.
- The 5-3 and 9-7 transforms and [symmetric
  kernels](part2-symmetric-kernels.md), classic, HT and mixed code-blocks, every
  progression, precincts, and every quantisation style. Derived steps need the
  structures described below.
- Any combination with regions of interest, quality layers, the other decoded
  Part 2 extensions, and everything that the general path admits.

## What callers see

The requests of the
[component transforms](part2-component-transforms.md#what-callers-see) serve
these codestreams too. A request for codestream components is served as it is
under Part 1.

A reduction by *n* levels is served when the first *n* levels, from the
highest resolution, split both directions of every component that the request
decodes. Their sub-levels do not matter. A reduction past a level that splits
one direction would scale the two directions differently, which
`discard_levels` cannot express, so it is refused by name.

A region or a selected tile gives the same samples as the whole image does.
The decoder reads only the tiles that the region touches, but it synthesises
each of them whole.

## Refused by name

| Case | Reason |
|---|---|
| Another Part 2 extension that is [not decoded](part2-signalling.md#not-decoded) | Not implemented; the refusal names the other extension |
| A reduction past a level that splits one direction | The request has one number for both directions |
| Derived quantisation (Equation E-5) where a sub-band is not a whole number of levels deep, or the lowest one is less deep than the number of levels | The equation gives no exponent, or one that the text does not settle |
| A code-block at least as large as its precinct in a direction that a level leaves whole | Two readings give different code-blocks; see below |
| A wide DFS index of zero or a segment that fits both widths | Zero cannot be selected and an unused definition can leave the [width ambiguous](part2-signalling.md#dfs-index-width) |
| An ADS level depth of zero | No structure is defined for it |
| Headers that count more than 32 Mi sub-bands | A bound of this decoder |
| JP2 and JPH files that hold such a codestream | They declare Part 1 or Part 15 codestreams |

These are invalid input:

- an index that no applicable header defines, or a DFS marker segment in use
  with no levels or more than 32;
- a string of sub-level splits that ends inside a level, or that has elements
  which no level reads;
- a number of precinct sizes other than one more than the number of levels;
- a precinct exponent less than the sub-levels of its resolution level;
- fewer quantisation steps than sub-bands;
- in a tile-part header, more steps than its own style gives sub-bands, or in
  the main header more than any tile-component that uses them has.

## Readings of the text

Page numbers are PDF pages of ISO/IEC 15444-2:2023.

| Subject | Text | Reading in use | Reason, and the other readings |
|---|---|---|---|
| Number of levels under an index (Tables A.7 and A.9, pages 28–30) | The field that counts levels in Part 1 holds an index, and nothing else counts them | The number of elements of the DFS marker segment. Precinct sizes, if present, must agree with it | A.3.3 gives one element to each level. The precinct sizes alone are optional |
| Which marker segment an index names (A.3.3 and A.3.4, pages 36–38) | DFS and ADS indices share the field | A main-header COD or COC names a DFS, and one in a tile-part header an ADS | The tables assign the two by header. An ADS of the tile comes before one of the main header with the same index, as tile-part segments do in Part 1 |
| First splits under an ADS (A.3.4, pages 37–38) | ADS has neither a number of levels nor first splits | Both come from the main header: from the DFS that the component's COC names, or else its COD, or else as many joint levels as that style counts | ADS describes the sub-levels alone. One tile COD can then give components different numbers of levels |
| A plain count in a tile-part header | Not described for a main header that names a DFS | The decomposition of Part 1 with that many levels | The tile-part style replaces the whole main-header style, as in Part 1 |
| End of the sub-level string (F.2.5 and Figure F.11, pages 78–80) | The printed comparisons would rewind the index while elements remain | When the string is used up at the end of a level, the next level starts where that level did | The printed comparisons would leave most strings partly unread. The reading in use gives the sub-bands that Table F.5 (page 83) lists for its sample strings |
| A string that ends inside a level, or has unread elements | Not described | Invalid | No level can complete the one, and no encoder has a use for the other |
| An empty sub-level string (F.2.5, page 78) | Every level splits to its full depth | Both ways at each sub-level | The clause states it |
| Sizes of the parts of a split (Table F.2, page 78) | The rounding of some high parts is printed as that of the low parts | Low parts round halves up and high parts round halves down | Otherwise the parts of an odd length hold more samples than their whole. This is the rounding of Equation B-15 of Part 1 |
| Levels between a sub-band and the tile-component (n_b, Table F.2, page 78) | A sum of the splits in both directions, over two | A split in one direction counts one half | Part 1 defines n_b for whole levels only, so derived steps with a half are refused |
| Steps in a main-header QCD or QCC (Part 1, A.6.4 and A.6.5, PDF pages 52 and 54) | As many as the tile-component with the greatest number of levels has sub-bands | As many as the tile-component with the most sub-bands that uses the marker segment | Only a tile-part header can name an ADS, so the main-header styles alone may give fewer. Counting them alone would leave steps for such tiles nowhere but in each tile |
| Order of sub-bands (F.2.4 and Figures F.4 to F.7, pages 75–77) | An order for the list of sub-bands, with packets and quantisation left to refer to it | One order for packets, quantisation steps and synthesis: the lowest band, then the bands of each resolution level, each split's parts from low to high and depth first | For the decomposition of Part 1 this is HL, LH, HH |
| Contexts of zero coding (Table F.1, page 74) | By the orientation of the first sub-level | HL and HX use the contexts of HL, HH those of HH, and every other sub-band those of LL and LH | HT code-blocks do not use the orientation |
| Precincts of a sub-band | Part 1 halves the precinct once in each direction | The precinct is halved once for each split of that direction in the resolution level | The precincts of a resolution level then cover the same samples in each of its sub-bands |
| Least precinct size of a resolution level (F.2.4, page 75) | At least the number of sub-levels of level N_L − r, for each resolution level r but the lowest | At least that of level N_L − r + 1 | F.2.5 numbers the levels from 1 (Figure F.9, page 79), and Part 1 makes resolution level r from the high parts of level N_L − r + 1. The printed index names a level zero for the highest resolution, and it would bound each other precinct by the depth of a level whose sub-bands it does not divide |
| Bound of a precinct on a code-block (Equations B-17 and B-18 of Part 1) | Part 1 halves the precinct before it bounds the code-block | Halved once for each split of that direction | In a direction that a level leaves whole, the literal equations would still halve it. The two differ only when a code-block is at least as large as the precinct, which is refused by name |
| Use of ADS for the decomposition of Part 1 (A.3.4, page 37) | Barred | Accepted | It has one meaning, and refusing it would serve nobody |

DFS and ADS fields whose widths the text gives in two ways are in
[Part 2 signalling](part2-signalling.md#readings-of-the-text).

## Bounds

A few bytes can describe 1,537 sub-bands and give them to each of many
tile-components. The headers are therefore resolved without listing them: the
strings are kept once, and a bound of 32 Mi applies to the sub-bands that the
headers of one codestream count. Each tile counts those of its components that
have such a decomposition there, whether its own header names them or not. The
sub-bands are listed when a tile is decoded, once for each structure among its
components. Every sub-band counts towards the 2 GiB that bound the packet state
of a tile, and of the tiles decoded at once ([general decoding
limits](general-part1-decode.md#limits)), and towards the storage of resolved
plans.

`inspect` does not check the packets of an HTJ2K codestream that holds a DFS or
ADS marker segment against its Ccap^15, so it can report such a codestream as
supported although its packets contradict it. The decode of a tile checks that
tile's packets, and refuses the contradiction as invalid.

These tile-components take a separate synthesis. It covers the whole
tile-component, checks 5-3 arithmetic for overflow, and handles levels that
split one direction on one thread.

Release builds on one host gave these figures. They are from single local runs
and are not a performance contract. They hold for components that share one
structure. Components with different structures take more time and memory,
within the same bounds.

| Codestream | Result |
|---|---|
| 1.7 KB, one 4096 × 4096 component without data, 32 levels of 48 sub-bands | Decoded in 0.6 to 1.1 s on one thread |
| Headers of up to 0.8 MB that give as many sub-bands to many components, in one tile or many, below and above the bounds | Decoded or refused in less than 2 s on 1 or 8 threads, holding at most 115 MB |

A 2048 × 2048 image with busy samples took 2 to 4% longer than under Part 1
with the 5-3 transform when a DFS marker segment described the same sub-bands,
and no longer with the 9-7 transform. With three joint sub-levels at each level
it took 14 to 20% longer, and with levels that split one direction less time.

A codestream without a DFS or ADS marker segment takes no work beyond the check
for one.

## Evidence

Streams are built in this repository from project-chosen structures. The test
encoder takes the tree of splits that a test writes out, never the strings of
the marker segments, so that it and the decoder reach the structure by
different routes. The bounds, layout, gain and depth of the 15 sub-bands of one
structure are worked by hand from the equations of Annex F, on a tile-component
that does not start at zero.

The tests cover structures with each kind of split at each depth, repeated and
empty strings, 48 generated structures, both transforms and block coders,
progressions, precincts, tiles, subsampled components and images one sample
wide or high. They also cover regions, reductions, quality layers, thread
counts, each level of precedence, derived and expounded steps, the other
decoded extensions, each rejection, and altered headers and packets.
Mixed-width streams check exact samples when either COD or COC selects a
wide index. Another combines a wide index with an ADS in a tile-part header.

The C ABI and the Python binding decode one such codestream and must match the
Rust facade.

The [independent comparison](part2-qualification.md) found exact agreement
with OpenJPH on one HT stream with a wide DFS index selected by COC.
That result does not cover the compact writer or ADS. No optional corpus
codestream uses this extension.

## References

ISO/IEC 15444-2:2023, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: A.2.3 (PDF pages 28–30), A.3.3 and
A.3.4 (pages 36–38) and Annex F (pages 72–96). ISO/IEC 15444-1:2024, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`: B.5 to B.7, B.12, E.1 and
Annex F.
