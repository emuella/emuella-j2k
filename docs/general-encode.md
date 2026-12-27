# General encoding

`encode_general` and its companions in the `emuella-j2k` facade write raw
JPEG 2000 codestreams by construct: the caller describes the image and how to
code it, and the encoder writes that structure or refuses it with a typed
error. It is the encoding counterpart of the
[general Part 1 decode path](general-part1-decode.md), and lives in
`emuella_j2k_codestream::general_encode`.

`encode_general_file` puts the codestream in a
[JP2 or JPH file](file-writing.md).

This document records its design and what it admits: any image area and tile
grid, quality layers by coding passes, by size or by quality, the reversible 5-3
and irreversible 9-7 transforms, precincts, tile-parts, progression order
changes, the optional marker segments, classic code-blocks of every style,
high-throughput (HT) code-blocks, both kinds in one component, components that
differ in how they are coded, and the digital cinema profiles. The extensions of
ISO/IEC 15444-2 have [a document of their own](part2-encoding.md). It was built
in [stages](#stages), was read by [other decoders](#independent-readers) and has
[measured](#time-and-memory) time and memory.

Clauses and pages are those of ISO/IEC 15444-1:2024, PDF pages, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`. Those that name Part 15
are those of ISO/IEC 15444-15:2019, retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`.

## Place beside the existing encoders

The facade's [other encoders](supported-profiles.md#i-want-to-encode-an-image)
are separate bounded profiles, some with their own admission, limits and
performance evidence. They keep their code, their output bytes and their
place: no request is rerouted to the general encoder, and the general encoder
shares nothing with them above the crates of transforms and code-block coders.

`general_part1_fixture`, the test-only synthetic encoder that checks the
decoder, also stays separate. The general encoder has its own geometry, tag
trees, packet headers and markers, written from the standard, so that neither
encoder can hide a misreading in the other and the decoder keeps a check that
does not come from production code. The HT cleanup encoder is the one part that
both use; other decoders [check it](#testing).

| File | Content |
|---|---|
| `general_encode.rs` | Parameters, admission, packet order, tile coding, markers |
| `general_encode/markers.rs` | Progression order volumes, comments, and the pointer and packed-header series |
| `general_encode/geometry.rs` | Annex B tiles, rectangles, precincts and code-blocks on absolute coordinates |
| `general_encode/packet.rs` | Packet headers: bit stuffing, tag trees and codes |
| `general_encode/layers.rs` | Quality layers, and the passes that each has of a code-block |
| `general_encode/distortion.rs` | What an error in a sub-band is worth in the image |
| `general_encode/rate.rs` | The search for layers of a target size |
| `general_encode/quality.rs` | The search for layers of a target quality |
| `general_encode/sets.rs` | The HT sets that layers with targets choose from |
| `general_encode/part2.rs`, `arrays.rs`, `decorrelation.rs`, `trellis.rs`, `decomposition.rs`, `wavelet.rs` | The [extensions of Part 2](part2-encoding.md) |
| `general_encode/execution.rs` | Threads, limits on storage and the stop flag |
| `general_encode/lines.rs` | Complete columns and rows of a forward wavelet level shared among threads |

The transforms come from `emuella-j2k-transform`, the reversible ones in their
checked form and the irreversible ones in `f64`, the classic code-block encoder
from `emuella-j2k-tier1`, and the encoders of the HT passes from
`emuella-j2k-ht`. Of those two the cleanup encoder is older and derives from
OpenJPH, as `THIRD_PARTY.md` records; the refinement encoder is written from
the text.

## Parameter model

An image is an area of the reference grid and a list of components
(`GeneralEncodeImage`, `GeneralEncodeComponent`). Each component has its own
precision, signedness, sampling separations, quantisation and guard bits, and a
plane of its own samples: `ceil(precision / 8)` bytes each, sign-extended when
signed, with a row stride. They are little-endian and adjacent unless the
component says otherwise. That is the form in which the decoder returns native
planes, so what is decoded can be encoded again without conversion. A component
may also be big-endian, or one of several interleaved in the same bytes, which
it borrows as they are.

`GeneralEncodeOptions` says how to code the image. Its fields are codestream
parameters, not presets: decomposition levels, code-block and precinct
exponents, code-block coder and style, progression, component transform, tile
size and tile-grid origin, how tiles divide into tile-parts, and the
[profile](#digital-cinema-profiles) to keep to. Everything the options do not
say is fixed and documented rather than exposed as an option with one legal
value. Every type is `#[non_exhaustive]` and built from a constructor or
`Default` and `with_` methods, so a stage adds fields without breaking callers.

`GeneralEncodeQuantization` also chooses the wavelet transform, because Part 1
allows no other pairing (Tables A.28 to A.30, page 53): `Reversible` is the 5-3
transform without quantisation, and `ScalarDerived` and `ScalarExpounded` are
the 9-7 transform with one step for LL or a step for every sub-band. It belongs
to the component, as QCD and QCC do. A step is a `GeneralEncodeStep`, the
exponent and mantissa of Table A.30, whose constructor refuses values that
their fields do not hold.

`GeneralEncodeCoding` is what COC can say of one component besides that
transform: levels, code-block size, coder and style, and precincts. The options
hold the coding of every component that has none of its own, and
`GeneralEncodeOptions::coding` returns it as a value to start from. A
component's own coding replaces the options' whole, so a precinct size set in
one never combines with the levels of the other. Whether to write COC or QCC is
the encoder's to decide: the caller says how each component is coded, not which
marker segment says so.

`GeneralEncodeCodeBlockStyle` is a set of the six styles of Table A.19 (page
49). All 64 combinations are legal for classic code-blocks, and none is a
preset.

`GeneralEncodeBlockCoder` says whether a component's code-blocks are classic,
HT or whichever is shorter, block by block, and for HT ones which passes to use
(`GeneralEncodeHtPasses`). The image is not asked for its coding technology as
a whole: what its header must declare follows from its components.

`GeneralEncodeMarkers` holds progression order changes, for the image or for a
tile, and the markers a codestream may do without: SOP, EPH, TLM, PLT, comments,
where the packet headers go, the [quality layers](#quality-layers), and the
[extensions of Part 2](part2-encoding.md), which are none unless asked for.
`encode_with_markers` takes it beside the options, and `encode` writes none of
them and one layer. The two types are apart because volumes, layers and comments
are lists that the caller owns: markers borrow them, while options stay plain
values without a lifetime.

Steps are the exponents and mantissas of the marker segment rather than sizes
in sample units, so nothing is rounded unseen. A caller that has a size takes
`GeneralEncodeStep::derived_for_size`, which gives the nearest step for scalar
derived quantisation and refuses a size that no exponent reaches. The size is
that of the finest level, before the gain of the sub-bands there, and each coarser
level has half the size of the one before. Without decomposition it is that of LL.
The step that is given, and written, is that of LL: a size of 0.5 for 8 bits and 5
levels gives exponent 13 and mantissa 0. The C interface, the Python binding, the
command line and the WebAssembly package [take a size
too](adapters.md#icc-profiles-and-step-sizes). It takes the
[coded depth](part2-encoding.md#the-model) of the component: that of the samples
unless a point transform makes another, and with component stages the one that
`general_encode_component_depths` gives. There is no default step: what loss is
acceptable is the caller's to say, and choosing steps for a rate or a quality
target is separate work.

`GeneralEncodeLayers` is an enum of the ways to say what each layer holds: by
coding passes, by size or by quality. A target of size or quality only chooses
the pass at which each layer leaves a code-block, so its search sits between
tile coding and packet writing, where each code-block's passes, lengths and
bytes are held apart from the packets.

`GeneralEncodeRegion` is a [region of interest](#region-of-interest) of one
component, a rectangle or a mask that the caller holds. How far the region is
scaled up is not a parameter: the text gives a least number, and more would only
cost bit-planes.

## What the encoder writes

| Parameter | Admitted |
|---|---|
| Image | Any area that ends at or before 2^32 - 1 on each axis, from any origin, and holds a sample of every component |
| Tiles | Any size and grid origin that B-3 and B-4 (page 81) allow, to 65535 tiles; or one tile that ends with the image |
| Components | 1 to 16384, each with its own precision, sign and sampling |
| Precision | 1 to 27 bits, signed or unsigned |
| Sampling | Separations 1 to 255 on each axis |
| Transform | Reversible 5-3 or irreversible 9-7, 0 to 32 decompositions, set for each component |
| Component transform | None, or on components 0 to 2 the reversible one with 5-3 and the irreversible one with 9-7. The three must share wavelet, sampling and precision (G.2 and G.3, page 154), but not sign, steps, decompositions, code-blocks or precincts |
| Quantisation | None with 5-3; scalar derived or expounded with 9-7, with any exponent of 0 to 31 and mantissa of 0 to 2047 |
| Guard bits | 0 to 7, set for a component or chosen by the encoder |
| Magnitude bit-planes | 1 to 30 in every sub-band, by equation E-2 (page 129) |
| Code-blocks | Every size of A.6.1: exponents 2 to 10, sum at most 12; set for each component |
| Code-block coder | Classic, HT or the shorter of the two for each code-block, set for each component; HT with a cleanup pass alone or with refinement passes too |
| Code-block styles | Classic: every combination of the six of Table A.19 (page 49). HT: none, or the vertically causal one (Part 15 Table A.3, page 37). Both kinds: any without bypass or termination on each pass (Part 15 A.4, page 38). Set for each component |
| Progression | All five; RPCL and PCRL only when every separation is a power of two (B.12.1.3 and B.12.1.4, page 97) |
| Progression order changes | Any number of volumes that fit one POC marker segment, 9361 up to 256 components and 7281 beyond, in the main header and in the first tile-part header of any tile |
| Precincts | Exponents 1 to 15 on each axis for each resolution level, or 0 at the lowest (Table A.21, page 49); 15 unless set; set for each component |
| Tile-parts | One a tile, or a new one wherever the resolution level or the component of the packets changes, to 255 a tile |
| Packet framing | SOP and EPH, each alone or both, on every packet |
| Pointers | TLM for every tile-part, PLT for every packet |
| Packet headers | In the bit stream, or all in PPM or all in PPT marker segments |
| Comments | Any number of 1 to 65531 bytes, binary or ISO/IEC 8859-15, in the main header |
| Region of interest | Maximum shift, of any samples of any component, in the main header; at most 15 magnitude bit-planes in each sub-band of that component |
| Extensions of Part 2 | [Point transforms, component stages of arrays, DC offsets, deadzones, trellis coded quantisation, arbitrary decomposition, symmetric kernels and the bypass start](part2-encoding.md) |
| Layers | 1 to 65535, each by the number of coding passes it holds, by size or by quality, over code-blocks of any kind |

The codestream is SOC, SIZ, any CAP, COD, QCD, a COC and a QCC for each
component whose coding or quantisation differs from what those say, with an RGN
for each that has a region of interest, any [marker segments of Part
2](part2-encoding.md#signalling), POC, COM, TLM and PPM in that order, the
tile-parts and EOC. A tile-part header is SOT, any COC that Part 2 asks for, POC,
PLT and PPT, and SOD. `Rsiz` is zero without HT code-blocks, a
[profile](#digital-cinema-profiles) or an [extension of Part
2](part2-encoding.md#signalling), which alone brings those. A packet none
of whose code-blocks holds a non-zero coefficient is written as an empty one.

COD describes component 0. QCD describes the first component that has as many
steps as QCD must hold, which is one for each sub-band of the component with
the most levels (A.6.4, page 52), or one derived step (Table A.28, page 53). So
one image has one main header however its description divides between options
and components. COC and QCC are written only where what they say would differ:
precincts of a level that a component does not have, or one derived step at two
numbers of levels, make no difference. A QCC speaks for its own component alone
(A.6.5, pages 53 and 54), so it holds the steps of that component's sub-bands
and no more. COD and COC list precinct sizes only when one in use is below the
maximum. The text does not say that components under a QCC may be left out of
the count, so component 0 has a QCC of its own where another component has more
levels, unless its step is derived.

### Tiles and tile-parts

Tiles are written in index order, and all tile-parts of one before the next.
Every tile-part gives its length and its tile's number of tile-parts. The
packets keep the order of the progression whatever the division, so a
tile-part holds the whole of a resolution level or component only where the
progression keeps its packets together: resolution levels in RLCP and RPCL,
components in CPRL. Elsewhere the same division makes more, smaller tile-parts,
and a tile that would need more than 255 is refused.

Wide sampling can leave a tile without a sample of some component. Such a
tile-component has no packets (B.6, page 86), and a tile where that holds for
every component is one tile-part without data. Only the image as a whole must
have a sample of each component.

A line of one sample is not filtered. At an even coordinate it is a low-pass
coefficient of the same value; at an odd one it is a high-pass coefficient of
twice its value (F.4.6, page 150), which the synthesis halves (F.3.6, page
140). Odd origins and tiles one sample wide reach the second case.

### Components of unlike levels

A progression runs to the most resolution levels of any component, and a
component has packets only at its own (B.12, page 96). Level zero is the LL band
of every component, so with unlike levels one resolution index stands for
unlike scales. Volumes must reach the last level of each component they cover.

Under the component transform the text asks for the same separation and
precision, and pairs each transform with a wavelet. It asks nothing of levels
or code-blocks, because the transform is applied to samples, before any
wavelet. The encoder admits components 0 to 2 that differ in those. Not every
decoder does: see [Testing](#testing).

### Code-block styles

The style decides where a codeword ends, and each is a segment with a length of
its own in the packet header (B.10.7.2, page 93):

| Styles | Segments of a code-block |
|---|---|
| Neither bypass nor termination on each pass | One |
| Bypass | The first ten passes, then by turns a raw significance and refinement pair and a cleanup pass. A [bypass start](part2-encoding.md#bypass-start) of Part 2 shortens the first |
| Termination on each pass, with or without bypass | One for each pass |

A raw pass that has nothing to say leaves a segment of no bytes. Raw bits fill
bytes from the top, with a zero after 0xFF, and no segment ends in 0xFF (D.6,
page 126). What fills the last byte is the encoder's to choose, unless
predictable termination is asked for: then it is 0 and 1 by turns, from 0, and
where a segment would end in 0xFF a byte of that follows. Arithmetic codewords
that end predictably use the flush of D.4.2 (page 125).

The other three change how passes are coded, not how they divide: contexts
reset after each pass, contexts that do not look below their stripe, and the
symbol at the end of each cleanup pass.

### Quality layers

A layer adds coding passes to what the layers before it hold of each code-block,
possibly none of some (B.8, page 88). The caller gives one number a layer: its
[size](#layers-of-a-target-size), its [quality](#layers-of-a-target-quality), or
with `GeneralEncodeLayers::Passes` how many passes, from its first, every
code-block has by the end of it. The numbers never fall, a code-block that has
fewer passes ends with its last, and 255, more than any has, stands for all.
Passes past the last number are neither coded nor written, so that the
codestream decodes to less than was given. The number counts from a code-block's
own first pass, not from a bit-plane of the image: it exposes what a codestream
can say, and is no measure of quality.

`One`, the default, writes what the encoder wrote before it had layers, byte
for byte, and so does `Passes(&[255])`, one layer of all passes.

**Packets.** Every layer has a packet for each precinct of each resolution
level and component, in the order that the progression gives it (B.12.1, pages
96 and 97), and one that no code-block adds to is a single zero bit. All count
towards the limit on packets. The state of a precinct carries over from layer
to layer: its two tag trees, in which a code-block first appears at the layer
that holds its first pass, and the length indicator of each code-block, which
only grows (B.10.2 to B.10.7, pages 91 to 93). An empty packet leaves it alone.

**Progression order changes.** A volume also ends at a layer,
`GeneralEncodeVolume::end_layer`, which like its other ends may lie past the
last and is then written as the number of layers. It has no first layer,
because the text gives it none: for each precinct it starts with the first
layer that no earlier volume has written (B.12.2, page 98).

**Lengths.** A layer may end inside a codeword segment that a later layer
continues. Its bytes are then a prefix of the segment; the encoder does not end
the codeword, so layers cost nothing but their packet headers. The text leaves
the length of such a prefix to the encoder, as long as every pass in it decodes
(D.4.3, page 125), with ones read past its end (D.4.1, page 124). The [Tier-1
encoder](../crates/emuella-j2k-tier1/src/pass_lengths.rs) gives the length of
every pass:

| Where a layer ends | Bytes of the segment that it needs |
|---|---|
| At the end of a segment, in any style | All, with their termination |
| Inside an arithmetic segment that goes on | To the first byte in which the finished segment differs from the top of the coder's interval at the end of the pass, `C + A` |
| Inside a raw segment that goes on | To the byte that holds the last bit of the pass, and the one after it where that byte is 0xFF |

The second follows from what an arithmetic codeword is. A decoder makes the
decisions up to a point for every code value in the interval that the encoder
had there, and for no other. The finished segment lies in that interval. A
prefix read with ones after it is the largest value that starts with it, so it
decodes when, and only when, the prefix is already below the top. This is the
least length but for one case: the coder never writes the largest values after
a byte of 0xFF, so there one byte fewer can at times be enough. The byte at the
cut is smaller than its counterpart in the top, so it is never 0xFF, with which
no contribution may end (B.10.7, page 93). Lengths never fall from one pass to
the next.

A segment that no layer continues is not cut but ended: coding stops at the last
pass that any layer holds, with the termination of the style. Predictable
termination demands this. It is a promise in the main header on how every
segment ends (D.4.2, page 125, and D.6, page 126), and a prefix does not keep
it. The passes of a layer of a target are chosen after coding, so there the last
segment of each code-block is ended again in that style.

Lengths are known only when the segment ends, because a carry can still change
bytes already coded. The encoder keeps the coder's state after each pass of the
open segment, at most 94, and settles them there.

**What decodes.** A decoder that stops after a layer has the first passes of
each code-block. It places a coefficient in the middle of the interval that its
decoded bit-planes leave (E.1.1.2 and E.1.2.2 with r = 1/2, page 130), so what
a prefix of the layers decodes to is settled by the numbers alone, and is the
same as for a codestream that has those passes in one layer.

That holds for the passes of one HT set as well. How the layers of a target
divide HT code-blocks is [another matter](#ht-code-blocks-in-several-layers).

### What a coding pass is worth

A layer of a target needs the error that remains when a code-block stops at each
pass. This is the measure. It is a sum over code-blocks, as J.13.3 (page 213)
needs it to be:

`error = sum over code-blocks of W * E(pass)`

`E(pass)` is the squared error of the code-block's coefficients in squared
steps, between the indices and what the decoder makes of their first bit-planes
as above. `code_block_pass_squared_errors` of the Tier-1 crate finds it for
every pass at once, from the indices alone, in whole quarters of a squared
step. It does not estimate from tables of fractional bits, as J.13.4 (pages 214
and 215) suggests an encoder may, so without a wavelet transform it is the
image's squared error exactly. With quantisation an index stands for the middle
of its interval. What the quantiser itself loses is then no part of `E`: no
choice of passes changes it, so it matters to a [target of
quality](#layers-of-a-target-quality) but not to where layers of a size are cut.

`W` turns squared steps of one sub-band into squared units of the samples:

| Factor | Value |
|---|---|
| Step | The square of the sub-band's step, or 1 without quantisation |
| Wavelet | The energy of the waveform that a coefficient of 1 synthesises, the product of one for the rows and one for the columns. For a level's low-pass and high-pass filters it is found level by level from the inner products of the shifted low-pass waveforms. [Kernels and decompositions](part2-encoding.md#weights-and-guard-bits) of Part 2 have weights of their own, found alike |
| Component transform | The energy that an error of 1 in the component has in the three it is made of: 3, 11/16 and 11/16 for the reversible one, the squared columns of the inverse for the other. [Component stages](part2-encoding.md#rate-control-with-stages) weigh by their arrays |

The weights hold away from the edges of a tile, where the filters fold, and the
sum over coefficients and code-blocks holds as far as their errors do not
correlate, which J.13.3 also grants. Rounding inside the reversible transforms
is left out. There is no visual weighting. The search counts errors in
fractions of each component's range, 2 to the power of its precision, so that a
component of more bits does not outweigh the others.

How well the measure foretells the squared error of the decoded image, as the
ratio of the two, over seven layers of 0.25 to 4 bits a sample of three
components of 256 by 256 samples, noise that grows across a slope:

| Transform | Without component transform | With it |
|---|---|---|
| None | 1.000 to 1.002 | |
| 5-3, 1 to 5 levels | 0.92 to 1.16 | 0.90 to 1.39 |
| 9-7, 1 to 5 levels | 0.94 to 1.05 | 0.86 to 1.21 |

The largest ratios are those of the smallest layers, whose errors are a large
part of the sample range: a decoder's clipping takes some of them away. The
least are those of the largest layers, where rounding to whole samples adds
error that the measure leaves out. A test keeps the ratio within 0.6 and 1.4
there and within 0.85 and 1.15 elsewhere.

Neither measure nor lengths depend on the number of threads or on the machine.
`E` is an integer, found inside one code-block. `W` is made of sums and
products of `f64` in one fixed order, without functions that a library might
round otherwise. The search for a size compares slopes, each found inside one
code-block, and never sums over code-blocks. The one for a quality does, on one
thread and in one order.

For an HT code-block the error after a pass is found in the same way. After a
cleanup pass every coefficient is known down to the last bit-plane of that pass.
The HT SigProp pass makes the next one known for coefficients that were zero
there, but for those of magnitude 1 that it does not reach, and the HT MagRef
pass for the others.

### Layers of a target size

`GeneralEncodeLayers::Bytes` gives each layer the most bytes that the
codestream may have with that layer as its last, and
`GeneralEncodeLayers::MillibitsPerSample` the same as a rate: thousandths of a
bit for each sample of every component, rounded down to a whole byte. The
numbers never fall. One number makes a codestream of one layer and that size.

**What is counted.** Everything from SOC to EOC: every marker segment, packet
header and body of the layers up to this one, in every tile. The tile-parts
that hold only packets of later layers are not. A reader that drops the later
layers and rewrites the codestream has that many bytes to store, so the size of
the last layer is that of the codestream itself. The count is exact but for a
few bytes too many where a tile-part or the main header needs more than one
marker segment of PLT, PPT or PPM, where TLM could need its wide fields, or
where progression order volumes would let a reader join tile-parts. No layer
exceeds its target.

**What is refused.** A layer whose empty packets and markers alone exceed its
target is `LayerTargetTooSmall`, which names the layer and the bytes it needs.
Under a [cinema profile](#digital-cinema-profiles) the target it names can be
the profile's limit for a frame, where markers such as long comments alone
exceed that.
That depends on geometry and markers alone, so
`general_encode_requirements` refuses it too, and an encode does before it
codes any sample. Nothing else about a target is refused: where no pass fits, a
layer is empty.

**How passes are chosen.** The method is the one that J.13 (pages 213 to 215)
describes for an encoder, which the text leaves free.

1. Every tile is coded with all passes and kept. Tier-1 records after each pass
   what it takes to end the code-block there, in the style of the component. Of
   an HT code-block [every HT set](#ht-code-blocks-in-several-layers) is kept.
2. Each pass gets a slope: the error it takes away for each byte, on the lower
   convex hull of the code-block's length and error. A pass between two
   corners of the hull has the slope of the edge over it, so that slopes never
   rise within a code-block. A slope is kept in 16 bits, as a logarithm in steps
   of 1/256 or finer.
3. A layer takes all passes above some slope. The least slope whose layer fits
   is found by halving. Among passes of just that slope, those of the first
   code-blocks of the image are taken, as many code-blocks as fit. A trial
   measures every packet, with its header written out, unless its passes alone
   have too many bytes or are those of an earlier trial. So what is chosen has
   been seen to fit.
4. Where code-blocks end is chosen first, for the last layer, since bytes
   before the end depend on it. The code-blocks are ended there. Then the
   layers take their passes in order, and the last one what remains.
5. Several layers need longer headers than one. If the last layer then exceeds
   its target, the blocks are ended again for fewer bytes. How many fewer is
   searched for between a number that fits and one that does not, until the
   last layer is within 1/128 of its target or the two numbers are as close. A
   number that ends them as the last one did is not tried again.
   HT code-blocks have no end to choose first, since a set takes the place of
   the one before. In a codestream with both kinds, if the last layer exceeds
   its target even without a pass of its own, the layers before it are chosen
   again to leave that much room.

A pass that takes no error away is left out unless every pass fits, as with
`u64::MAX` for the last layer, which stands for all passes, or for the best
frame that fits under a [cinema profile](#digital-cinema-profiles). A smaller
target for an early layer also leaves room for the headers of later ones where
their targets are close to it.

The slope is a local measure: a code-block may have a pass that does not fit
while a smaller one would. In the tests, five layers of code-blocks of 8 by 8
samples come within 40 bytes of their targets, and layers of the default 64 by
64 within one part in a hundred.

**What many layers cost.** A packet that holds any pass tells of every
code-block of its precinct, or of groups of them that are still out. A block
that is still out where some of its neighbours are in takes a bit for each layer
until it comes in, also for the empty ones in between (B.10.3 and B.10.4, page
92). So many layers a few bytes apart are mostly headers, the more so the
smaller the code-blocks. An image of 512 by 512 samples has 16384 code-blocks of
4 by 4 samples, about 2 KiB of such bits a layer. In one, 100 layers spread
evenly from 8000 to 20000 bytes ended at 8707 bytes, no better than the first
layer alone. Up to 60000 bytes they filled the target, for less than a tenth of
what one layer of that size gains over the first. With code-blocks of 64 by 64
samples the same 100 layers lost little. No error tells of this; the last layer
is at least about as good as the first would be alone, with room left for the
empty packets of the later layers. Leaving layers empty that are mostly headers
does not help: the bit of a code-block that is still out is owed for every layer
passed, empty or not. Tried on the image above, a layer whose headers were
longer than its passes was left empty. The 100 layers to 60000 bytes then ended
1.7 dB better, still 3.6 dB below one layer of that size, but those between had
nothing for their targets and were up to 2 dB worse. The 100 layers to 20000
bytes did not change. Fewer layers or larger code-blocks do help. The search
takes time for each layer too: 0.02 seconds for those 100 layers with
code-blocks of 64 by 64 samples, and up to 6 seconds with those of 4 by 4.

**Quantisation.** The search drops passes and does not choose step sizes. An
irreversible component should have steps fine enough that the target is met by
leaving passes out: at coarser ones the codestream may be complete below its
target.

### Layers of a target quality

`GeneralEncodeLayers::PsnrMillidecibels` gives each layer the least peak
signal-to-noise ratio (PSNR) that the image is to have when it is decoded up to
that layer, in thousandths of a decibel. The numbers never fall. 0 asks for
nothing, and `u32::MAX` for every coding pass.

**What the ratio is.** `-10 * log10(e)`, where `e` is the mean, over every sample
of every component, of the squared error as a fraction of the squared peak. The
peak is 2 to the power of the component's precision, less 1, signed or not. A
subsampled component counts for as many samples as it has. The error is taken
before any colour conversion of a file, but after the inverse component
transform.

**How the encoder finds it.** It does not decode. It adds up, for each
component, or for the three together that a component transform mixes:

- the error of the passes that are left out, as [measured
  above](#what-a-coding-pass-is-worth);
- the error that the quantiser leaves in what is kept, found from each
  coefficient and the middle of its interval, with the same weights;
- the error of rounding, in the decoder, to whole samples and in the 5-3
  transform to whole coefficients.

The last is fitted to measurements of noise, not derived. With `x` the sum of
the first two for each sample, in squared units of the samples, it is
`x * most / (x + half)`, so that nothing is added where nothing is lost. For the
irreversible transforms `most` is 1/12, the variance of a value between two
whole numbers, and `half` 0.04. For the reversible ones `half` is 0.25 and
`most` is 0.4 for the first level, 0.5625 of that for the second and so on, and
0.17 more under the component transform. Without this term images of 8 bits fell
4 to 5 dB short of a target of 55 dB.

**How near a decoder comes.** The number is thus one for the reconstruction that
the encoder assumes, and a decoded image may be better or worse. The table has
the largest shortfall, in dB, of our decoder's output below the target, over
14179 layers of 20 to 55 dB with classic code-blocks: images of 192 by 192
samples of 8, 12 and 16 bits, one component and three, with and without the
component transform, 1, 3 and 5 levels, and derived steps of 2, 1 and 1/8 of a
level.

| Image | No wavelet | 5-3 | Quantised, no wavelet | 9-7 |
|---|---|---|---|---|
| Noise | 0.6 | 1.4 | 1.9 | 0.1 |
| Noise over a slope | 0.6 | 1.4 | 1.9 | 0.2 |
| Fine regular texture | 0.6 | 1.5 | 2.0 | 0.5 |
| Two values, in rectangles | 1.3 | 1.3 | 2.7 | 0.5 |
| Noise in octaves, as in photographs | 0.7 | 3.2 | 2.0 | 1.2 |
| The same with edges | 0.6 | 2.7 | 2.0 | 0.8 |
| Two slow waves, without noise | 0.7 | 4.4 | 2.0 | 2.1 |

The largest shortfall of this set was 4.4 dB, of the waves under five levels of
the 5-3 transform at 27.5 dB. Three quarters of the layers fell short by at most
0.1 dB, nine in ten by 0.5 dB and 95 in 100 by 1.1 dB. The same images and
targets with HT code-blocks, of cleanup passes alone or with refinement, and
with both kinds in a component, fell short by no more: 4.4 dB at most and 1.1 dB
in 95 of 100 layers. They exceed a target by more, 5.4 dB at most where classic
ones do by 4.6 dB, because a layer takes a whole HT set or none.

**No bound is proved, and very smooth images can fall further short.** The largest
shortfalls recorded are of paraboloids of 256 by 256 samples under the 5-3
transform: 6.0 dB with five levels, at 37.5 dB, and with eight levels **8.1 dB
with classic code-blocks and 8.0 dB with HT ones**, both at 22.5 dB. What makes
the difference:

- The measure adds the errors of coefficients as though they did not correlate.
  In a smooth image, coded by a few coefficients, they do, and more so under the
  5-3 transform, whose waveforms are further from orthogonal. This also works the
  other way: some layers were 3 to 5 dB better than their targets. It holds for
  the components that a component transform mixes as well.
- Without a wavelet, errors of quantisation and rounding depend on the few
  values that an image has. A step of 1 is the extreme: every sample is an
  index, and its half step rounds the same way everywhere.
- At low targets the decoder clips samples to their range, which takes some of
  the error away.

Reversible components without a wavelet or component transform reached every
target exactly, since there the measure is the error of the samples. A caller to
whom the number is a promise should decode the layer, measure it, and ask for the
difference more. A decoder that does not place a coefficient in the middle of its
interval, as the standard permits, also gives something else.

**What is refused.** A layer whose target exceeds what every pass gives is
`LayerTargetTooHigh`, which names the layer and the ratio that every pass gives.
That ratio is the encoder's estimate too, and as a target it is accepted. A
decoder can do far better than it where a step is finer than a sample, since
rounding to whole samples may undo an error that the estimate counts. The
refusal depends on the samples, so only the encode tells. A reversible component
reaches any number with every pass, and only quantisation sets a bound. Nothing
is said of size: a target of quality sets no limit but `max_output_bytes`.

**How passes are chosen.** Every tile is coded with all passes and kept, and each
pass has its slope, as for a size. A layer takes all passes above some slope, and
those of just that slope from the first code-blocks of the image, as few as bring
the error to the target or below. Both are found by halving, and each trial sums
the error of every code-block. The passes chosen are thus those that take away
most error for their bytes, not the fewest bytes for the target under every
choice. Packet headers have no part in it, so the choice for a layer does not
depend on the others. Two equal numbers make the second layer empty. A pass that
takes no error away is written only for `u32::MAX`.

### HT code-blocks

Without layers of a target, a code-block has one HT set (Part 15 B.1, page 40),
in either of two forms:

| Form | Passes | Segments | Zero bit-planes |
|---|---|---|---|
| Cleanup | A cleanup pass over every bit-plane | One | One less than the sub-band has |
| Refined | A cleanup pass over all but the last bit-plane, and the HT SigProp and HT MagRef passes over that one | Two; the refinement passes share the second | Two less than the sub-band has |

The packet header counts the zero bit-planes down to the cleanup pass's own, not
to the first one that a coefficient reaches, so they are the same for every
code-block of a sub-band in one form.

`GeneralEncodeHtPasses` chooses between them, and either way the decoder gets
every quantisation index back. The refinement passes alone cannot promise that.
The HT SigProp pass reaches a sample only when a neighbour is already
significant (Part 15 7.4, page 28), so an index of magnitude 1 without one is
lost, whatever follows. The encoder looks for such an index before it codes the
block, and gives a block that has one the cleanup form. So it does for a block
with no magnitude above 1, whose cleanup pass would have nothing to code, and
in a sub-band of one bit-plane.

The two refinement passes write towards each other in one segment, and share
its middle byte where their bits agree (Part 15 F.4, page 77, which is
informative). Every segment ends below 0xFF and holds no pair of bytes above
0xFF8F (Part 15 7.1.1, page 12).

With a component in the image that may have HT code-blocks, `Rsiz` says that
CAP follows, and CAP has the one entry of Part 15 (A.5.2, page 44). Its fields
(Part 15 A.3, pages 35 to 37) say what the description settles before any
coding:

| Field of Ccap15 | Value |
|---|---|
| Kinds of code-block | Both in one tile-component where a component asks for both; otherwise all HT, or each tile-component of one kind where some components are classic |
| HT sets | One a code-block, or several where more than one layer has a target |
| Region of interest | Whether any component has one |
| Headers | Heterogeneous when a tile has its own progression order changes or packet headers are in PPT; otherwise homogeneous (Part 15 8.5, page 31) |
| Transform | Whether a component that may have HT code-blocks uses the 9-7 transform |
| Magnitude bound | The least that Part 15 8.7.3 (pages 32 and 33) allows for the bit-planes declared in the sub-bands of components that may have HT code-blocks, with those that a region of interest adds, whether or not a coefficient reaches it |

COD and COC say of a component that its code-blocks are HT, or that they may be
of both kinds, but not which passes the HT ones have, so components that differ
only in that share them.

Two statements of Part 15 disagree on what `SPcod` and `SPcoc` say of a
component whose code-blocks are all HT. In a codestream that CAP declares to
have only HT code-blocks, A.3.2 (page 36) has bits 6 and 7 both zero. The page
image of the published text reads the same, so this is no fault of our
transcription. The rest of the text is against it:

- A.4 (page 37) gives a component with bit 6 at zero no HT code-blocks, and one
  with bit 6 at one and bit 7 at zero HT code-blocks alone.
- A.3.6 (page 36) uses the same bit 6 to tell which components have HT
  code-blocks.
- The note in A.3.2 itself allows both bits to be one in such a codestream,
  which its rule would not.
- 8.2 (page 31) defines the set of such codestreams by their code-blocks, not
  by these bits.

The encoder follows A.4 and writes bit 6 as one and bit 7 as zero. OpenJPH and
OpenJPEG accept that, as [Testing](#testing) records, and our decoder, which is
[qualified on the Part 4 codestreams](testing.md#revision-25-derived-set-results),
refuses bit 6 at zero there.

### HT code-blocks in several layers

`GeneralEncodeLayers::Passes` divides the one HT set above. Its cleanup, HT
SigProp and HT MagRef passes are the first three passes of the code-block, and a
layer may end after any of them. The cleanup pass ends a segment, and a layer
that ends between the other two cuts the segment they share (Part 15 B.3, pages
40 and 41) after the byte that holds the last bit of the HT SigProp pass. That
byte is never 0xFF.

One set gives few places to end, and nothing between nearly all of a code-block
and none. The layers of a target therefore choose among several. An HT set
codes the code-block anew: its cleanup pass holds every bit-plane from the first
down to one, and its refinement passes most of the next. A classic pass adds to
those before it; a finer HT set takes the place of a coarser one. So:

- The encoder codes a set for every bit-plane of the code-block, each with its
  refinement passes where `GeneralEncodeHtPasses` asks for them and there is a
  bit-plane for them.
- Each layer takes from a code-block nothing, the rest of the set that the layer
  before began, or a finer set from its start. It takes one new set at most, so
  the first packet of a code-block has one cleanup pass, as B.3 demands.
- What a pass is worth depends on what the layers before hold: a finer set costs
  all of its bytes and gains only the difference in error. The slopes are found
  again for each layer, on the convex hull from where the last layer ended.
- Sets that no layer takes are passed over. Those before the first one taken are
  zero bit-planes, which the packet header counts, as far as the first layer
  that has any code-block of the precinct knows of them. Later ones are three
  passes without a byte each, which B.3 allows for this. The first segment of a
  code-block is never empty.
- A layer never ends after a pass that leaves more error than one before it, or
  as much for more bytes. The last set leaves none but the quantiser's, so a
  layer of every pass decodes to what an encode without layers does.

With one layer of a target, a code-block has one set and the codestream needs
nothing that other HT codestreams do not. With more, bit 13 of `Ccap15` says
that there may be several (Part 15 A.3.3, page 36), and a decoder that takes one
set a code-block, as Part 15 8.3 (page 31) lets some do, cannot read it. None of
the other readers installed here can, as [Testing](#testing) tells: FFmpeg
refuses it, and OpenJPEG gives wrong samples for some, without an error.

**What several layers cost.** What earlier layers hold of a code-block is of no
use once a later one codes it again. Peak signal-to-noise ratio in dB, of an
image of 512 by 512 samples of 8 bits with edges and texture under the 5-3
transform, at rates in bits a sample:

| Code-blocks | Layers | 0.25 | 0.5 | 1 | 2 |
|---|---|---|---|---|---|
| Classic | Four | 43.9 | 49.5 | 52.4 | lossless |
| Both kinds | Four | 43.9 | 49.5 | 52.4 | lossless |
| HT, cleanup alone | Four | 39.0 | 42.3 | 47.8 | 53.5 |
| HT, cleanup alone | One of that rate | 39.0 | 45.8 | 51.3 | 56.9 |
| HT, with refinement | Four | 39.1 | 43.8 | 48.4 | 54.2 |
| HT, with refinement | One of that rate | 39.1 | 46.2 | 51.9 | 56.7 |

Refinement passes help: they give more places to end, and a layer that only adds
them to the set before loses nothing. A component of both kinds keeps the
shorter form of each code-block, which is mostly the classic one, and is little
worse than classic code-blocks alone. So HT code-blocks suit a few layers far
apart in quality, and an image that is to have one size should have one layer.

### Classic and HT code-blocks in one component

`GeneralEncodeBlockCoder::Mixed` codes each code-block both ways and keeps the
one of fewer bytes, or the HT one of two alike, which costs less to decode. The
bytes counted are those of the block's codeword segments. Its few bits in the
packet header are not, because they depend on other blocks of the precinct as
well. The HT candidate has the form that `GeneralEncodeHtPasses` gives it, as
above. A code-block without a non-zero coefficient is left out of its packet
whatever its kind. The choice is made for all passes, before there are layers,
and the same with any: a code-block of either kind is then divided as its kind
is.

What the headers declare is settled before coding, so a component of both kinds
is declared even where every block turns out to be of one: Part 15 A.3.2 and
A.4 (pages 36 to 38) say that there may be both, not that there are.

Nothing but the packet header tells a decoder which kind a code-block is (A.4,
page 38). The first length of an HT block starts with a zero bit, and its
length indicator is above the initial 3, which takes at most three bits more
than the lengths need. A classic block spends no more on the indicator than its
length needs, so either the indicator stays at 3 or the length starts with a
one. That holds because a classic block here is one codeword segment, which is
why bypass and termination on each pass are not allowed. Of the styles left,
all apply to the classic blocks and only the vertically causal one to the HT
ones.

### Region of interest

`GeneralEncodeComponent::with_region` marks samples of a component that are to
be coded before all others, by the maximum shift method of Annex H (pages 156 to
159). `Rectangle` gives columns and rows counted from the component's first
sample, not from the reference grid's origin, and `Mask` a byte for each sample,
which is in the region if it is not zero.

**Mask.** The wavelet coefficients that the region's samples are made of are
found as H.3.1 (page 157) directs, by going back through the inverse transform.
Each of its lifting steps makes the samples of one parity from themselves and
their two neighbours, so a step adds the neighbours of what is marked: two steps
for the 5-3 transform and four for the 9-7. This is done on every level and in
every tile, whose edges the transform does not cross. The result is the
coefficients of H.3.1.1 (page 158) for the 5-3 transform and of H.3.1.2 for the
9-7.

**Scaling.** Those coefficients are multiplied by 2^s, and all others, the
background, keep their values. `s` is the most magnitude bit-planes of any
sub-band of the component, which satisfies equation H-6 (page 157) whatever the
samples. So every bit of the region lies above every bit of the background, and
a decoder tells the two by size alone: the mask is not in the codestream. RGN
holds `s` (A.6.3, page 51). Each component has a mask and an `s` of its own
(H.3.2, page 159), in the main header for all tiles.

**Precision.** A sub-band of `M` bit-planes codes `M + s` (equation H-3, page
156), and block coding here ends at 30. A component with a region therefore has
at most 15 in each sub-band, which is checked from the parameters before
anything is coded. The text lets a coder without that room drop the last bits of
the background (H.3.4, page 159). This one refuses the image instead, so that
all of it still decodes.

| Samples, 5-3 | Guard bits that fit | |
|---|---|---|
| To 12 bits | 2 | Any image |
| 13 bits | 1 | `MagnitudeOverflow` where coefficients exceed one guard bit |
| 14 bits | 0 | `MagnitudeOverflow` where any coefficient exceeds its nominal range, as one sample at the lower end does |

Components 1 and 2 under the reversible component transform take one bit less.
With quantisation the limit is on the step, whatever the precision of the
samples: the exponent and the guard bits less one are at most 15 together. When
the encoder chooses the guard bits, it takes as many of its usual ones as fit.

**Order.** In a code-block the region's coding passes come first by
construction. Layers of a target size or quality also take every pass of every
region of the image before any of a background, whatever either is worth, and
components without a region count as background. Among the region's passes, and
then among the others, the worth decides as [above](#layers-of-a-target-size).
So once a layer holds anything of the background, the region is whole: exact
with the 5-3 transform, and with the 9-7 as good as its steps make it. With both
kinds of code-block, a last layer too small for the region can leave some bytes
unused, because HT code-blocks then do not go on to the background either.
Layers by coding passes hold the passes that the caller names. In them the
region is ahead in each code-block, but a code-block of background alone gets
passes too.

The [worth of a pass](#what-a-coding-pass-is-worth) counts the region's
coefficients as they are after a decoder has scaled them down. A target quality
is therefore still one of the whole image.

**Component transform.** A sample of the image is made of three components
there. A region of the image is whole early only when the same samples are
marked in all three, which the encoder leaves to the caller.

A [cinema profile](#digital-cinema-profiles) has no region.

Not offered: a different region or `s` for each tile, masks that take in whole
sub-bands (H.3.5, page 159), and dropping bits of the background.

### Progression order changes

A volume (`GeneralEncodeVolume`) is a range of resolution levels and a range of
components, up to a [layer](#quality-layers), in one progression. Volumes are
written in the order given, and may overlap: a packet goes with the first
volume that covers it, as B.12.2 (page 98) has it. A volume that finds nothing
left to place adds nothing. Together the volumes must cover every packet of
each tile they serve, or the image is refused.

A tile's own volumes replace the image's for that tile (A.6.6, page 54). Both
replace the progression of the options, which COD still declares. RPCL and PCRL
in any volume need separations that are powers of two, in every component.

An end may lie past the image's last level or component. A component end past
the last is written as the number of components; the packets are the same, and
OpenJPEG misreads the larger values.

### Optional markers

SOP segments number a tile's packets from zero across its tile-parts, and start
again after 65535 (Table A.40, page 61). EPH ends each packet header wherever
the header is written.

PLT lengths count what the bit stream holds of a packet: its SOP segment, its
header with any EPH, and its data. A header packed into PPM or PPT is not
counted (A.7.3, page 59).

PPM, PPT and PLT series put as much in each segment as fits and restart their
index in each header. No packet header, and no packet length, is divided
between two segments. TLM is written with the smallest fields that hold its
tile indices and lengths, and without indices when each tile has one tile-part.

Four choices of the text are not offered, because nothing here needs them yet:
PLM, which repeats PLT in the main header; CRG; comments in tile-part headers;
and POC in a tile-part after the first. The encoder adds no comment of its own.

### Digital cinema profiles

`GeneralEncodeOptions::profile` is `Unrestricted` unless set. `Cinema2k` and
`Cinema4k` write `Rsiz` 3 and 4 (Table A.10, page 43), and hold the codestream
to what Part 1 asks of those profiles (A.10.1, pages 65 to 72). They take the
frame rate, which sets the byte limits, as a `GeneralEncodeFrameRate`: some
frames in some seconds, so that 24000 in 1001 is exact.

**A profile sets nothing else.** The caller gives every parameter, as without
one, and the encoder refuses the first that breaks a constraint with
`InvalidParameter`, before it looks at a sample. `general_encode_requirements`
refuses the same. The names are these:

- `frame_rate`: at most 60 frames a second at 2K, and 30 at 4K.
- `image size`, `image origin`, `tile_size`: at most 2048 by 1080 samples at 2K
  and 4096 by 2160 at 4K, from the origin, in one tile.
- `component count`, `separation`, `bits_per_sample`, `signed`: three
  components of unsigned 12-bit samples, none subsampled.
- `decomposition_levels`: up to 5 at 2K, and 1 to 6 at 4K, alike in every
  component.
- `block_coder`, `code_block_exponents`, `code_block_style`: classic
  code-blocks, 32 by 32, without a style.
- `precinct_exponents`: 7 and 7 at the lowest resolution level, and 8 and 8 at
  every other. Levels that a component does not have are not looked at.
- `quantization`: the 5-3 transform in all components or the 9-7 in all. Steps
  are free.
- `region`: no [region of interest](#region-of-interest).
- `progression`, `tile_parts`: CPRL, and tile-parts by component.
- `progression_volumes`, `tile_progressions`: none at 2K. At 4K, two for the
  image, in CPRL: every resolution level but the highest, then the highest. With
  tile-parts by component that makes six tile-parts, of which the first three
  hold the frame at up to 2K. None for a tile.
- `packet_headers`, `tile_part_lengths`: headers in the bit stream, and TLM
  written.
- `quality_layers`: one, of any kind.

SOP, EPH, PLT, comments, guard bits and the component transform are free.

**Sizes.** By equation A-8 (page 71), a frame has as many whole bytes as
250 million bits a second leave it, and its first three tile-parts, headers
included, as 200 million bits a second leave each. Those are all of a component
at 2K, and its part up to 2K at 4K. `GeneralEncodeProfile::max_frame_bytes` and
`max_component_bytes` give both. A finished codestream above one is refused with
`LimitExceeded` and what it has.

One layer of a target size does not run into that. The search for its passes
takes the profile's limits with the target, so `Bytes(&[u64::MAX])` asks for the
best frame that the profile has room for. Where a component alone is above its
limit, the search first drops the passes of that component that are worth the
least for their bytes, and then chooses among what is left for the frame. The
other components keep their share. `One`, `Passes` and `PsnrMillidecibels` say
what the frame is to hold, so there the limits only refuse.

Two readings of the text are ours:

- The frame limit counts the whole codestream, from SOC to EOC. The text leaves
  open whether the main header counts. This is the stricter reading, by a few
  hundred bytes without comments.
- The transform is one for all components, since the text has a single choice of
  it set in every COD and COC.

The number of decompositions is to be the same in every image of a distribution.
One encode sees one frame, so this is the caller's to keep.

What other documents ask of digital cinema packages, such as those of SMPTE and
DCI, is neither checked nor claimed. Nor are the other profiles of Part 1, the
scalable and long-term storage ones of cinema among them.

### Exponents and guard bits

For reversible coding with Part 1 or HT blocks, the general encoder chooses
the exponents suggested by equation E-10 (page 131). It starts with the
component precision, adds one for either difference component of the
reversible component transform, then adds the base-two logarithm of the
sub-band gain (Table E.1, page 129). With quantisation the caller supplies
the steps.

E-10 is in the informative section E.2 (pages 130–131). It gives one method
for calculating the exponent. The binding reconstruction rules in E.1
and E.1.2 (pages 129–130) use the signalled exponent and guard bits to
count magnitude bit-planes (E-2). With a reversible transform the
step is one, and decoding all those planes recovers the signed coefficient
exactly (E-7). A.6.4 and Tables A.28 and A.29 (pages 52–53) allow a
shared guard count of one and a five-bit exponent per band. The reference
to E-5 in Table A.29 does not prescribe E-10. E-5 derives irreversible steps
from one signalled pair (E.1.1.1, page 130). Part 15 retains this Part 1
syntax and inverse quantisation after HT block decoding (6.1–6.2 and A.1,
pages 10–11 and 35). The
[bounded one-level HT encoder](architecture.md#bounded-reversible-htj2k-encode-and-jph-output)
can therefore fit its exponents to the coefficients it actually has.

A sub-band has its exponent plus the guard bits less one magnitude bit-planes.
Two guard bits hold any input. The 5-3 filters' worst-case gains tend to 1.72
for the low-pass and 2.87 for the high-pass chain, so no coefficient of an
`R`-bit component exceeds 2.96, 4.94 or 8.24 times `2^(R - 1)` in LL, HL or LH,
and HH, against capacities of 4, 8 and 16. The 9-7 filters' gains stay below
1.39 and 2.63, and since a step's exponent sets both its size and its
bit-planes, the capacities are the same or larger. A test measures those gains
from the transforms themselves, from even and odd coordinates and over short
lines, where the edges weigh most.

The encoder therefore writes two guard bits for a classic component, or as near
to two as the sub-bands have room for. For a component that may have HT
code-blocks it writes three where there is room. The coefficients need no more
than two, and the third is a choice for compatibility that the text allows: a
component may have zero to seven (Table A.28, page 53). An HT code-block of a
sub-band with two can fill every bit-plane that the sub-band declares, and
FFmpeg takes some such blocks for damaged ones, as [Testing](#testing) records.
The third guard bit adds one to the count of zero bit-planes for a given
cleanup pass. CAP covers the extra plane where the current bound would be too
small. The cleanup bytes themselves stay the same.

A DC offset of Part 2 can [need more](part2-encoding.md#dc-offsets), which are
added to these, and so can a [kernel](part2-encoding.md#weights-and-guard-bits).

The encoder settles the guard bits from the parameters, before any tile is
coded, because the main header declares them for the whole image. Guard bits
that the caller sets are written as set: a value that leaves a sub-band outside
1 to 30 bit-planes is refused from the parameters. Either way, guard bits that a
coefficient does not fit are never raised: the image is refused as
`MagnitudeOverflow`.

The decoder's Tier-1 store holds 30 magnitude bit-planes, and the encoder
declares no more. Without quantisation, three guard bits then admit 26 bits and
two 27, or one bit less under the component transform, whose difference
components need one more. At 27 bits with the transform those two components are
written with one guard bit, which all but the extremes of their range fit. An
image that does not fit is refused as `MagnitudeOverflow` once its coefficients
are known, and encodes without the transform. Wider precision needs wider Tier-1
storage and is not planned here.

A derived exponent falls by one with each level finer than the coarsest
(equation E-5, page 130). The encoder restricts all derived exponents to
0–31. The [decoder](general-part1-decode.md#scalar-derived-quantisation)
also accepts negative results when the guard bits leave enough magnitude
bit-planes. Over more than 30 decompositions no first exponent
keeps every sub-band within 1 to 30 bit-planes, so derived steps stop there;
expounded ones do not.

### Quantisation and its error

A step stands for `2^(R + g - exponent) * (1 + mantissa / 2048)` in the units
of the samples (equations E-3 and E-4, pages 129 and 130), where `R` is the SIZ
precision, with or without the component transform, and `g` is the sub-band's
gain. A coefficient is divided by the step and truncated towards zero (equation
E-9, page 130). Truncation loses less than one step, and a decoder that
reconstructs to the middle of the interval, as ours does, misses by at most
half a step, or by less than one where the index is zero. (A
[trellis](part2-encoding.md#errors-of-a-trellis) chooses otherwise.) A sample's error is
at worst the sum of those errors weighted by the synthesis filters' responses.

The transforms run in `f64` at every precision, so a component of 27 bits keeps
every step it can declare. The irreversible component transform is not quite
undone by its inverse, because the text rounds the weights of both: that alone
costs up to 32 parts in a million of the largest sample, a whole level from
about 15 bits. No step size recovers it.

### Refusals

| Error | Cause |
|---|---|
| `InvalidParameter` | A value or combination outside the table above, or a plane shorter than its component; names the parameter and component |
| `LayerTargetTooSmall` | A quality layer whose [target size](#layers-of-a-target-size) the headers and markers alone exceed, or a [profile's](#digital-cinema-profiles) frame limit that they do; names the layer and the bytes it needs |
| `LayerTargetTooHigh` | A quality layer whose [target quality](#layers-of-a-target-quality) every coding pass together does not reach; names the layer and the ratio they give, as the encoder estimates it |
| `LimitExceeded` | More than 65535 tiles, 2^22 tile-components, 2^22 packets or 255 tile-parts in a tile, or 2^20 code-blocks in a sub-band of a tile; more volumes than a POC marker segment holds, 256 marker segments in a TLM, PLT, PPM or PPT series, or a packet header too long for one PPM or PPT segment; a codestream above the byte limits of its [profile](#digital-cinema-profiles); or more working or output bytes than [the caller allows](#limits-and-storage) |
| `Cancelled` | The caller's stop flag was set |
| `SampleOutOfRange` | A sample that its declared precision cannot hold; names its place in the component's plane |
| `MagnitudeOverflow` | Coefficients that the guard bits do not hold, as above |
| `AllocationFailed`, `SizeOverflow` | Storage that cannot be had, or a tile-part over 2^32 - 1 bytes |
| `Internal` | A failed invariant; no input is meant to reach it |

The facade reports `InvalidParameter`, without the component,
`LayerTargetTooSmall`, `LayerTargetTooHigh`, `LimitExceeded`, `Cancelled` and
`SampleOutOfRange` as the `J2kError` of the same name. `MagnitudeOverflow`
becomes an `InvalidParameter` that names `guard_bits`, storage that cannot be
had `AllocationFailed`, `SizeOverflow` `InvalidInput`, and `Internal`
`InternalInvariant`.

The room that TLM, PPM and PPT need depends on the coded data, so those refusals
come after coding. A packed header of under 64 KiB is about 1600 code-blocks at
the worst, or fewer under a style that gives each a length for every pass, and
precincts keep a packet below that.

Samples are never clamped or masked: a value outside the declared precision is
an error in the caller's description, and would not round trip.

## Limits and storage

All parameters, plane sizes and counts are checked before any working storage
is reserved, apart from what the checks need, which is reserved within the
limit: the matrices of component stages, the sub-bands and weights of
decompositions and kernels, the packet schedules of [progression order
changes](#progression-order-changes), and the packet list of one tile at a time
when tiles divide into tile-parts.

The decoder has separate [limits](general-part1-decode.md#limits). A large
number of small precincts or code-blocks can give a valid tile more packet
state than this decoder accepts, even for a small region. Before encoding, a
Rust caller can pass the same image, options and markers to
`general_encode_decoder_packet_state`, with the planes' strides set but their
samples still empty. The returned `GeneralEncodePacketState` identifies the
first tile in raster order with the largest count. If `bytes > maximum`,
the decoder will refuse that tile. Try smaller tiles or larger precincts or
code-blocks, and check again. The encoder does not enforce this bound.

This query runs the checks of `general_encode_requirements`, then uses the
decoder's packet-state calculation on every tile's geometry. The count covers
all coded components, including those left by Part 2 component stages. It
depends on this build's data layouts. The query uses storage for planning,
headers and geometry without allocating the decoder's precinct and code-block
state. It is separate so that encoding and ordinary requirements checks incur
no extra walk over the tiles.

Fitting the packet-state bound alone does not guarantee a decode. For example,
the decoder holds at most 256 Mi coefficients of a tile's whole
planes. Above that it takes a region from the coefficients the region needs,
and refuses, for a region too, a tile that it can only synthesise whole, such
as one with a reversible component above 16 bits. A whole-image decode has its
own sample limits.

A thread codes and writes tiles one at a time, in storage that each uses again.
For each sample of the tile-component being coded, or of three together under
the component transform:

| | Bytes a sample |
|---|---|
| 5-3 | 4 |
| 9-7 | 8, and 4 more in one component at a time |
| Region of interest | 2 more in one component at a time |

A [point transform](part2-encoding.md#bounds) adds a table of at most 256 KiB.
A [trellis](part2-encoding.md#bounds) adds nothing to what is counted. [Component
stages](part2-encoding.md#bounds) hold up to all planes of a tile at once, at 4
bytes a sample. [Decompositions and kernels](part2-encoding.md#bounds) add a few
tens of KiB.

To that add 128 KiB for the state of the block coder, and a record for each
code-block, codeword segment and packet of the tile, in every layer, and its
coded data besides the output. With layers every coding pass is a record like a
segment, since any layer may end there, and the packet headers of the tile are
held together until its packets are written. A code-block coded both ways holds
both results there until the longer is dropped. The packet headers of a
tile-part are held apart until it is written, those for PPM until the end, and
TLM takes eight bytes a tile-part; PPM and TLM segments are then inserted after
the main header, in the output's own storage. The coded data and the output
grow by doubling, so either may hold up to about twice its content, and three
times while it moves to a larger buffer. Coefficients, tables and output are
reserved fallibly.

`GeneralEncodeControl` limits both kinds of storage, and by default neither: an
image is no larger than the samples its caller already holds, and the counts
above bound the rest.

- `max_working_bytes` is the most working storage held at once, whatever the
  number of threads. `general_encode_requirements` tells what an image needs
  before its coded data, from the description alone and before its samples
  exist. An encode checks that much before it allocates any, but for the
  matrices of component stages and what decompositions and kernels come to,
  which it needs for the check and counts first.
  The coded data of a tile depends on the samples, so it is counted as it grows,
  before each growth. The marker segments of the main header, less the comments,
  are counted beside both. [Tables and arrays of Part
  2](part2-encoding.md#bounds) can make them large.
- `max_output_bytes` is the longest codestream to return. Storage for it never
  grows past that, and the old storage counts as working bytes while a larger
  one takes its place. The comments are added up first, and refused before any is
  copied where they alone take more: many may borrow the same bytes. Storage
  that the caller's own vector already has is used first.

Layers of a target size or quality are chosen once the whole image is coded, so
then the coded data of every tile is held at once, all of its passes, with a
record of 32 bytes for each pass, and for a quality 8 bytes more for each pass
and code-block. An HT code-block has the coded data of its sets for every
bit-plane, which comes to a few times that of the finest alone. All that is
counted as it grows, tile by tile. The state of the
search, a few bytes for each code-block, precinct, tile, component and layer,
follows from geometry and is part of what `general_encode_requirements` tells.

Storage that would double grows by what is needed instead where a limit leaves
no room to double. Storage that did double leaves less for the rest, so just
above the least limit that serves, another may not. The count excludes the
image, the output, the stacks of threads, and records that are few and small
beside the 128 KiB: a program that meters every allocation holds the encoder to
it.

The working bytes in `general_encode_requirements` include the serial line
buffers. Sharing a wavelet level uses optional storage from the same
`max_working_bytes` allowance. For an active rectangle of width W and height H
each participating thread, including the caller, needs the following.

| Storage | Amount per thread |
|---|---|
| References to disjoint parts of the rows | H mutable slice descriptors |
| Panel of complete columns | 16 × H samples |
| Column and line scratch, reused for rows | The larger of (L + 1) × H and L × W samples |

For 5/3 each sample takes four bytes (`i32`) and L is two. For 9/7 each
sample takes eight bytes (`f64`) and L is one. The descriptors and samples
together may take at most 32 MiB for the level. For example, at 2048 × 2048
on eight threads with 16-byte slice descriptors, this comes to 1,507,328 bytes
for 5/3 or 2,621,440 bytes for 9/7.
The encoder reduces the thread count to fit. It charges and fallibly reserves
both buffers before changing a sample. If either reservation fails the encoder
releases any storage and charges and uses the serial transform. It frees the
descriptors after the column pass and the samples after the row pass, before
the next level or code-block coding. No further component plane is needed.

## Threading

The number of threads never changes the codestream. One limit,
`GeneralEncodeControl::max_threads`, covers tiles, wavelets and code-blocks,
including the calling thread. Zero is invalid and the cap is 64. Left unset,
the limit is the size of rayon's current pool with the `parallel` feature and
one otherwise. A `std` build can use an explicit higher count even without
`parallel`. The encoder starts its own scoped threads. A build without `std`
runs serially.

The encoder allows one thread per 65,536 samples, with at least the caller.
With enough tiles for that count and enough storage, each thread codes whole
tiles. These join in tile order. Each such worker uses one thread within its tile.
Otherwise the encoder takes one tile at a time and can share each component's
wavelet levels and then its code-blocks. This applies both when writing tiles
as they are coded and when retaining them for layer selection.

Sample loading and the component transform stay on the tile's thread.
Each standard 5/3 or 9/7 level can use as many threads as its own active area
allows, with at least 16 columns and one row per thread. Each worker gathers
up to 16 adjacent complete columns at a time, runs the checked line kernel
on each and writes the coefficients back to its own part of every row.
All workers join before the horizontal pass divides up the complete rows.
That pass joins before the next level splits the low-pass rectangle. Every
line keeps the phase and extension of the whole axis at this level. The 9/7
kernel keeps the same order of floating-point operations.

Levels with fewer than two useful threads, including single rows and columns,
use the serial routine with its handling of lone high-pass samples. Special
[Part 2 decompositions and kernels](part2-encoding.md#bounds) stay on the tile's
thread. Code-blocks start only once the coefficients are complete and are
stored in component, resolution, precinct, sub-band and raster order whatever
the progression.

If a thread cannot start in a wavelet pass, the caller joins those that started
and completes the remaining groups. Errors are collected in group order.
Several threads can hold more coded data than one, so an encode that fails on
several runs again on one unless cancelled. The serial result stands. This
keeps the same error for an image with several faults and preserves any
success within a one-thread limit. Several threads may fit where one does
not because their storage grows in different steps.

`GeneralEncodeControl::stop` is a flag that any thread may set. The encoder
reads it before each code-block, wavelet level and tile. On a shared level
it also checks before each panel of columns and each row of the horizontal
pass. Cancellation takes precedence over other worker errors. The encoder
joins the workers and returns `Cancelled` without retrying.
`encode_general_into` preserves the caller's original bytes on any error.
Planning reads the flag for each resolution level of each volume and component,
for each precinct, and between sorts of at most 65,536 packets to keep the
wait bounded. The search for layers of a target size or quality
reads it for each code-block of every trial, and for each precinct whose packets
it measures. The search runs on one thread, and its choice does not depend on
how many coded the image.

## Public API

| Function of `emuella-j2k` | Use |
|---|---|
| `encode_general` | An image and its options to a codestream |
| `encode_general_with` | The same, with `GeneralEncodeMarkers` and `GeneralEncodeControl` |
| `encode_general_into` | The same, appended to the caller's vector, which keeps what it held if the encode fails |
| `general_encode_requirements` | Samples, code-blocks and working bytes of an image, without its samples |
| `general_encode_decoder_packet_state` | Tile index, packet-state bytes and decoder bound, without samples |
| `general_encode_components` | The components of an `ImageView`, planar or interleaved, in either byte order |

The types are those above, re-exported, so that a component with its own
sampling is described directly and no second model of the parameters exists.
`general_encode_components` serves the images that the other encoders take:
planes of one size. Its components can be changed before they are encoded. It
takes an image of any `ColorModel`, CMYK included, since a codestream does not say
what its components are. The other encoders take grey and RGB alone.

Containers stay outside: a raw codestream is what the encoder returns, and the
core crate's [file writer](file-writing.md) wraps it.

The [C ABI](../crates/emuella-j2k-capi/README.md#encoding) takes the same
parameters for codestreams and files, including the [Part 2
options](adapters.md#part-2-encoding) for raw codestreams, and returns the same
bytes. A cancellation handle in place of the flag stops an encode from any
thread. The decoder packet-state query is available in Rust only.

## Testing

A round trip through our own decoder shows that the two agree, not that
either is right, so the encoder is checked in layers.

- **Against the text.** Geometry, tag trees, pass and length codes with one
  segment and several, bit stuffing, a whole packet header, main-header fields,
  the coding and quantisation fields of components unlike in both, step sizes,
  quantised indices and the packet order of each progression, from the grid's
  origin and off it and over components of unlike levels, are compared with
  values worked out by hand from the clauses, with inputs of our own. The tiles
  of a cut grid are listed in the same way, and one small codestream of several
  tiles and tile-parts is written out by hand whole. So are others that hold
  every optional marker, in each place for the packet headers. The forms of
  TLM, packet lengths of one to five bytes, the division of a series into
  segments and the order that overlapping volumes give are also worked by hand.
  So are raw passes, with and without predictable termination, for blocks small
  enough to code on paper, and where codewords end under each style. HT
  refinement segments are worked by hand for blocks of a stripe or two, with
  their stuffing and shared byte, and so are the passes, segments and zero
  bit-planes of a block in each form, every field of CAP, and the lengths that
  tell an HT block from a classic one beside it.
- **Against each kind alone.** Components of both kinds are compared, block by
  block, with the same image coded all classic and all HT. The kind that the
  packet header shows, the passes, zero bit-planes and bytes of each block must
  be those of the shorter one, or of the HT one of two alike. The images give
  blocks of each outcome, at 8 and 16 bits, with and without quantisation, and
  at sizes from 4 by 4 to 64 by 64.
- **Against the emitted bytes.** A test walks finished codestreams with a
  parser of its own and compares what the markers say with what is there: TLM
  with each tile-part's index and length, PLT with the span of each packet, SOP
  numbers with a count, and PPM and PPT with the headers that the same image
  has in its bit stream.
- **Round trips.** `crates/emuella-j2k-test-support/tests/general_encode.rs`
  encodes and decodes through the public `decode`, comparing every sample.
  Without quantisation the comparison is exact: every precision, sign and
  component transform over noise, full-scale alternation and smooth content; 0
  to 32 decompositions; all 45 code-block sizes; all progressions over mixed
  sampling, precision and sign; every image of up to nine by nine samples;
  component counts to 16384; and images long enough for several precincts.
  Origins and tiles are covered by lines and columns from every small origin
  under every small tile size and tile origin; declared precincts and each
  tile-part division in every progression; the component transforms in tiles;
  an image that ends at 2^32 - 1; and 65535 tiles. Regions, single tiles and
  reductions of tiled images are compared with crops of the input, and lossless
  reductions with a 5-3 low-pass filter written out in the test. Every
  combination of the optional markers, places for the packet headers, tile-part
  divisions and progressions round trips, with volumes for the image, for a
  tile and for both. Partial decodes, which may follow the pointers, match
  those of the same image without markers. All 64 combinations of code-block
  styles round trip over block sizes from the smallest to the largest and
  contents from one bit-plane to 27, and again in tiles under each component
  transform, the reversible one with the optional markers. Components unlike in
  wavelet, levels, code-blocks, style and precincts together round trip in
  every progression and tile-part division, with and without component
  transforms. Components of unlike levels also decode in part. HT code-blocks,
  in both forms and with and without the causal style, round trip at every
  precision under each transform and component transform; at all 45 code-block
  sizes; for images of up to nine by nine samples; and in tiles, beside classic
  components, with every progression, tile-part division, place for the packet
  headers and kind of progression order change. They decode, whole, reduced and
  in a region, to exactly what classic ones do. Components of both kinds go
  through all of that too, and round trip in all 16 combinations of the styles
  they allow. The HT crate's own tests hold
  refinement segments of blocks to 4096 samples to its decoder. Longer series
  cover 65792 packets in a tile, 65535 tiles, and volumes over 16384
  components.
- **Layers.** Packet headers of several layers, with blocks that start late,
  pause and end inside a segment, are worked by hand, and so are the orders of
  all five progressions over two layers and those of volumes that end at a
  layer, with their POC marker segment. The lengths of raw passes are worked by
  hand too. Those of arithmetic ones are held to what they claim after every
  decision of random codewords: they decode, and one byte fewer does not but in
  the case above. For blocks in all 64 styles each pass is decoded from its
  length, and what comes back has the error measured for it. Coding that stops
  at any pass ends with the termination of the style: after a cleanup pass a
  block is coded as the same block without its lower bit-planes, and in a raw
  pass predictable termination changes only the filling bits, to 0 and 1 by
  turns. `general_encode_layers.rs` decodes through the public `decode`: in
  every style, without a wavelet transform, 32 layers leave exactly the squared
  error measured for their passes. Every style in every progression, with tiles,
  precincts, tile-parts, markers, volumes and both transforms among them,
  decodes in every prefix of its layers to what one layer of the same passes
  does, and in whole to what the image does without layers. Unit tests also cut
  every code-block at passes of its own. The sub-band weights are held to the
  energy of single coefficients put through the inverse transforms, and 65535
  layers decode.
- **Layers of a target size.** Unit tests write each prefix of the layers again
  as a codestream of its own, without the later layers' packets. It is as long
  as the search has measured, never above its target, and close below it. They
  do so in every style and every progression, with every place of headers,
  tile-parts, tiles, volumes and markers among them. Every number of threads
  gives the same codestream. A target one byte short of the empty packets is
  refused with the number of bytes that an encode of no passes has. Slopes are
  compared with convex hulls worked by hand. The errors that the measure
  foretells are compared with those of the decoded image as
  [above](#what-a-coding-pass-is-worth). In `general_encode_layers.rs` the
  error falls from each layer to the next in all 64 styles and five
  progressions, and a target leaves less than half the error of as many bytes
  in which every code-block has the same number of passes. A reader written in
  that test, which takes the bounds of packets from PLT alone and nothing from
  the encoder, cuts such prefixes of LRCP codestreams too, in one tile and two:
  each is within 60 bytes of its target, and decodes to what those layers do. The
  layers also reach a JP2 file, and each prefix decodes from it. A count of the
  reads of the stop flag shows that a stop at any of a few hundred places in
  planning and searching ends the encode.
- **Layers of a target quality.** `general_encode_layers.rs` measures the PSNR
  of every prefix that our decoder gives, over 128 by 128 samples of four of the
  images in the [table](#layers-of-a-target-quality). The shortfall is held to
  0.35 dB for noise, 1.6 dB over a slope, 2.4 dB in octaves and 4.5 dB for the
  waves. Reversible coding without a wavelet must reach every target. In every
  style and progression, over tiles and components unlike in sampling, precision
  and quantisation, noise stays within 0.3 dB below its target and 0.4 dB above,
  and any number of threads chooses the same. A target out of reach is refused,
  and the ratio that the refusal names is then accepted. Unit tests compare the
  search with the error of one code-block less, which must miss the target, and
  stop it at places throughout.
- **Layers of HT code-blocks.** All of the last three points hold of HT
  code-blocks, with cleanup passes alone and with refinement, and of both kinds
  in a component, and the tests run over each. Packet headers with sets that are
  passed over, before the first layer and after it, are worked by hand, and so
  are the slopes of a second layer. What layers with targets decode to is held
  to what they say they are: each prefix of them, written again with one set for
  each code-block, the last that it holds, gives the same samples. The errors of
  the passes are worked by hand for a small block and found again in the decoded
  image. The HT crate cuts segments of refinement passes after the first pass
  and compares what its decoder makes of them with that pass coded alone.
- **Error bounds.** With quantisation the same file holds every sample to the
  largest error that its steps allow, computed from equations E-3 to E-9 and
  the response of a synthesis filter written out in the test, tile by tile. The
  filter is itself held to a known response: a constant must come back as that
  constant. The bounds cover every precision, sign and content above over fine,
  unit and coarse steps, derived and expounded, with and without the component
  transform; 0 to 30 decompositions with derived steps, and 31 and 32 with
  expounded ones; every count of guard bits; and every progression over mixed
  components. Steps fine enough to leave no error must decode exactly,
  including steps unlike in every sub-band, which a step used in another's
  place would not.
- **Region of interest.** The marks of a transformed plane are compared, for
  both transforms at small sizes and every kind of origin, with the coefficients
  that H.3.1.1 and H.3.1.2 give, taken sample by sample and level by level in
  the test. Small cases, the bytes of RGN and the fields of CAP are worked by hand,
  and the limit on bit-planes is tested at its last value and one past it.
  `general_encode_region.rs` then decodes every prefix of eight layers through
  the public `decode`, for every kind of code-block, a set of classic styles and
  every progression, with both transforms, tiles, origins, sub-sampling and the
  component transform. A component without a region must stay blank until the
  region of the others equals that of the whole image, so a coefficient missing
  from the mask fails it. The whole codestream must decode as one without a
  region does, to the input samples where nothing is quantised.
- **Threads, limits and cancellation.** The codestream of every kind of coding
  is compared over numbers of threads, by tiles, wavelet lines and code-blocks.
  The [wavelet tests](../crates/emuella-j2k-codestream/src/general_encode/lines/tests.rs)
  compare complete planes against serial results, including padding, odd
  origins, short final rows, singleton axes and the bits of 9/7 coefficients.
  They require overlapping work in both passes, stop each pass from a worker
  and simulate refused starts. Each limit is tested at the least value that
  one thread needs, which must serve any number of them. The output length
  and the storage settled by the description are also tested one byte short. A flag set at the start and one set while
  other threads work both stop the encode. In all of these the caller's vector
  must keep what it held. `general_encode_facade.rs`, beside the round trips,
  repeats that through the facade, with its errors and image views.
- **Profiles.** `general_encode_cinema.rs` has a checker of its own, written
  from the text, that reads a codestream and names each constraint of a cinema
  profile that it breaks. Every constraint is broken alone: the encoder must
  refuse it by name, and the checker must find it in what is written without the
  profile. Frames of every number of decompositions, from one sample to the
  widest and tallest, with every free marker and kind of layer, must pass the
  checker, decode, and be what is written without the profile but for `Rsiz`.
  Noise above the limits at the highest frame rate, of the frame and of a
  component at 2K and 4K, must be refused whole and come within 200 bytes of the
  limit in a layer of a target size. The first three tile-parts of a 4K frame,
  with empty packets for the rest, must decode as that frame does at half the
  size.
- **Allocations.** The [allocation meter](../crates/emuella-j2k-test-support/examples/general_encode_allocations.rs)
  checks peak live allocations against working limits with the output reserved
  beforehand. It covers one and four threads over tiles, precincts, component
  counts, transforms and coders. At the ordinary grain it also requests eight
  threads for a 129 × 4097 reversible tile and a 65 × 4097 irreversible tile
  with layer size targets. These check serial requirements before samples
  exist, serial stream digests, tight and generous limits, short output,
  rollback and recovery. The [allocation refusal tests](../crates/emuella-j2k-test-support/tests/failed_allocations/lines.rs)
  deny each optional buffer separately for both wavelets.
- **Fuzzing.** `general_encode_round_trip` in the codestream crate's fuzz
  workspace takes an image, its regions of interest, coding, markers, threads
  and limits from its input, or a frame of a cinema profile, whole or with one
  constraint broken. An encode may refuse them as invalid, but not fail otherwise; what it
  writes must be the same on one thread and on several, and decode, to the input
  samples where nothing is quantised or left out. A limit may only refuse the
  encode, and that on output exactly when the codestream is longer. Each prefix
  of its layers must decode as one layer of the same passes does. Layers of a
  target must decode in every prefix, those of target sizes in whole within the
  last one. A first byte of 239 selects a single greyscale tile with a
  standard wavelet, 8 or 16 bits, variable stride, origin and level count,
  and widths around multiples of 16. This path compares the serial bytes
  with a request for two, three, four or eight threads and checks a tight
  working limit against the serial result. It decodes the complete stream
  and compares reversible samples with the source. Fuzz and unit-test builds
  use a grain of 64 samples.
- **Extremes.** Images built from the signs of the filters' responses reach
  the worst-case coefficients at 25 to 27 bits. They round trip, or are
  refused as described above.
- **Refusals.** Each parameter, and each counted limit, is tested at its last
  admitted value and one past it. `AllocationFailed` and the 2^32 - 1 byte
  tile-part limit are tested only in the functions that raise them, not
  through an encode that large. `Internal` has no test, since no input is
  known to reach it.
- **Independent readers.** Other decoders read the output as black boxes in
  local runs. They set no expected value, and only summaries are recorded. A
  matrix of every feature is [below](#independent-readers). Its images are at
  most 140 samples a side, so before it a fixed set of 201 by 143 samples in
  both HT forms covered 1 to 16 bits, the causal style, precincts and tiles
  with code-blocks of 16 by 8, 64 by 64, 1024 by 4 and 4 by 1024: OpenJPH 0.32
  and OpenJPEG 2.5 decoded all 512 lossless ones to the input samples. The runs
  that follow were of single choices.

  The choice of three guard bits for HT code-blocks was tested on 3000 random
  grey and colour images of 1 to 16 bits, each written once with it and once
  with the two bits used before. With two, FFmpeg 9 reported damage in 40 images
  coded all in HT code-blocks with cleanup passes alone, and in 25 with
  refinement passes, and gave wrong samples for them. With three it did so in
  two, whose all-classic form it reports as damaged as well: they have small
  precincts in a position order, as [below](#independent-readers). For the other
  2998 it gave the samples it gave for the all-classic form, in both HT forms
  and with both kinds of code-block, and for the 308 lossless images of 8 or 16
  bits the input samples. OpenJPEG and OpenJPH read the lossless images of one
  kind exactly, those two among them. The third bit added 0.015 per cent to the
  bytes.

  A further 1500 images, of components that drew their own levels and
  quantisation, compared QCD for component 0 with QCD for the component with the
  most steps. OpenJPEG and FFmpeg read the 285 all-classic codestreams that
  changed to the same samples as before.

  For layers, 300 grey and colour images of 1 to 16 bits drew 2 to 6 layers,
  their passes, every classic style, both transforms, tiles, precincts,
  progressions, tile-parts and markers; a fifth had volumes, one of which ended
  at a layer. OpenJPEG 2.5 decoded each of the 1200 prefixes of their layers to
  exactly what it gave for one layer of the same passes, which is written by
  coding that stops there, and the 225 lossless images in whole to the input
  samples. It gave no warning, so none of predictable termination. FFmpeg 9,
  which was asked for whole images alone, gave for 289 the samples it gave for
  one layer. It refused the other 11 for having more tile-parts than it takes.
  Neither says anything of whether a contribution could be shorter.

  For layers of a target size, 300 JP2 files of 2 to 6 layers drew the same
  choices, from 20 by 20 to 249 by 249 samples: 100 each of bytes, of bits a
  sample, and of coding passes that leave some out. Four were refused, for
  targets below their headers. OpenJPEG 2.5 read every prefix of the other 296
  without a warning. It gave what our decoder gives for all but one of the
  prefixes with the 5-3 transform, there within one level, and for the others
  within one level up to 12 bits and three at 16. The error against the input
  samples never rose from one layer of a target size to the next, and those that
  ended with every pass came back exactly. FFmpeg 9 was asked for whole images.
  It refused 12 for having more tile-parts than it takes, and the 37 others of
  8 or 16 bits came within one level of our decoder. It warns of the position
  where some segments end under selective bypass or termination of each pass,
  as it does for the same images in one layer.

  For layers of a target quality, 300 JP2 files of up to 6 layers drew their
  style, transform with derived steps, tiles, precincts, progression and
  markers, from 20 by 20 to 249 by 249 samples. OpenJPEG 2.5 read all 1129
  prefixes without a warning. With the 5-3 transform it gave exactly what our
  decoder gives, and with the 9-7 it came within one level up to 12 bits and
  three above. The PSNR of its output was never further than 0.013 dB from ours,
  so the largest shortfall was the same for both: 2.6 dB. FFmpeg 9 decoded the
  33 whole images of 8 or 16 bits to within one level of our decoder. Targets
  that every pass missed were refused 39 times, and the ratio that the refusal
  named then served.

  For layers of HT code-blocks, 960 images drew the same choices, a quarter each
  with cleanup passes, with refinement and with both kinds in either form, and a
  quarter each in one layer of a target size, and in up to six by passes, by
  size and by quality. Those with one HT set a code-block are read by others.
  In one layer of a target size, OpenJPEG 2.5 gave for all 120 images of HT
  code-blocks alone what our decoder gives, within one level up to 12 bits and
  three above, and exactly for the 5-3 transform but in one image, 152 samples
  of which were off by one. OpenJPH, which takes neither derived steps nor PPM
  nor several layers, agreed with our decoder there and in the 49 others it
  read. FFmpeg 9 was asked for the images of 8 or 16 bits, with both kinds among
  them: 32 of one layer and 32 of several by passes. It came within one level
  of our decoder in all 64, and with the 5-3 transform gave the same samples.
  OpenJPEG read most prefixes of layers by passes alike, but failed where the
  cleanup and refinement passes of a code-block came in different layers, also
  in codestreams of one code-block that FFmpeg read exactly.

  None of them reads several HT sets in a code-block. FFmpeg refused all 60 such
  images it was given for the bit of `Ccap15` that announces them. OpenJPEG
  either refused them for more than three passes in a code-block or gave samples
  far from ours without an error. **Several HT sets, and so more than one layer
  of a target with HT code-blocks, are implemented from the text and
  self-checked.**

  For digital cinema, 257 frames of 2K and 243 of 4K drew their size, 43 of them
  the largest of their profile, their decompositions, transform and steps, one
  layer by size, by quality or whole, the frame rate up to the highest, SOP, EPH
  and PLT. The encoder refused 21: 19 whole frames of noise above the limit, and
  2 with a quality that every pass missed. OpenJPEG 2.5 read the other 479
  without a warning and gave exactly what our decoder gives with the 5-3
  transform, and within one level with the 9-7. So it did for the 234 frames of
  4K at half the size. FFmpeg 9 did the same for whole frames, and gave each the
  pixel format of digital cinema. Of those frames, 18 were within 200 bytes of
  their limit and none above. **Neither reader tells whether a frame keeps its
  profile.** That rests on the text and on the checker above.

## Independent readers

A black-box matrix drew 24000 images at random from every parameter above except
layers of HT code-blocks and of a target size or quality, which have a [matrix
of their own](#quality-layers-raw-and-in-files): 1 to 140 samples a side, one to
five components, 1 to 27 bits, signed or not, every kind of code-block,
transform and marker, and settings of a component's or a tile's own. The encoder
refused 69 for their parameters, such as guard bits that do not hold the
coefficients, and our decoder read the other 23931 as it should. OpenJPEG 2.5.4,
FFmpeg 9.0.2 and OpenJPH 0.32 then read them. A lossless image must come back as
the input samples. A quantised one is compared with what our decoder gives, and
counts as read when it is close: the text leaves the reconstruction point and
arithmetic of a decoder open.

**No codestream was found wrong.** Every image that a reader refused or read
otherwise is accounted for by one of the causes below, but for a few refusals
given with them, each of an image that another reader or the text supports. The
table counts the images with each feature and how many each reader read as we
do. An image has many features, so a low count tells what a reader leaves out
and not where it differs.

| Feature | Images | OpenJPEG | OpenJPH | FFmpeg |
|---|---:|---:|---:|---:|
| All | 23931 | 18561 | 3095 | 14365 |
| Classic code-blocks alone | 10710 | 10272 | – | 6966 |
| HT code-blocks, cleanup pass alone | 5119 | 4291 | 1576 | 2746 |
| HT code-blocks with refinement passes | 4979 | 4128 | 1534 | 2752 |
| Both kinds in one component | 4299 | 0 | 0 | 1999 |
| Classic components beside HT ones | 1420 | 373 | 0 | 0 |
| Code-block styles | 7826 | 5811 | 668 | 4586 |
| Several tiles | 6795 | 5267 | 861 | 4035 |
| Image or tile grid off the origin | 7143 | 5534 | 936 | 4228 |
| Component transform | 7241 | 5029 | 682 | 3983 |
| Component transform, unlike levels | 1347 | 0 | 21 | 339 |
| Sampling separations above 1 | 4432 | 3419 | 256 | 241 |
| Components unlike in coding | 3291 | 1036 | 56 | 839 |
| Components unlike in samples | 3739 | 2834 | 53 | 489 |
| Signed samples | 5990 | 4599 | 487 | 2530 |
| Derived steps | 5615 | 4339 | 0 | 2217 |
| Expounded steps | 8338 | 6414 | 1060 | 4279 |
| 17 to 27 bits | 2807 | 2197 | 209 | 0 |
| 17 to 27 bits in HT code-blocks | 1103 | 942 | 209 | 0 |
| Declared precincts | 7141 | 5537 | 848 | 4106 |
| Several layers | 2677 | 2557 | – | 1748 |
| Volumes in the main header | 3606 | 2730 | 321 | 2148 |
| Volumes of a tile | 1431 | 1033 | 132 | 859 |
| Overlapping volumes | 3254 | 2441 | 300 | 1931 |
| Overlapping volumes, component transform | 999 | 671 | 49 | 549 |
| Tiles in several tile-parts | 3650 | 2560 | 392 | 1651 |
| SOP or EPH | 8575 | 6605 | 1095 | 5168 |
| TLM or PLT | 8489 | 6583 | 1113 | 5007 |
| PPM | 2487 | 1955 | 1 | 1303 |
| PPT | 2330 | 1535 | 1 | 1219 |
| A tile without a sample of some component | 97 | 33 | 2 | 0 |

OpenJPH was given the 8278 images with an HT component, none mixed and one
layer. "–" is for what a reader was not given.

What a reader leaves out or takes otherwise, with the images concerned:

- **OpenJPEG** refuses components of both kinds of code-block (4299), a
  component transform over components of unlike levels (681 others), PPT in a
  tile of several tile-parts (276) and codestreams in which a tile has no body
  data at all (28). The index of a PPT restarts in each tile-part, as the text
  has it do (A.7.5, page 60). With volumes for the image and others for one of
  its tiles, where the text lets the tile's replace the image's (A.6.6, page
  54), it refused 43 and misread 28 of 163. FFmpeg read 47 of those that
  OpenJPEG did not read as we do, all of them as we do. It refused 14 of 47
  with a tile that lacks a component, by no rule that we found; for these the
  text gives the component no packets, and our reading rests on that and a
  codestream written by hand.
- **FFmpeg** does not implement more than four components, separations that are
  not a power of two, more than 16 bits, classic components beside HT ones,
  more than 32 tile-parts in a tile, or sets of components for which it has no
  pixel format. It refuses PPT in a tile of several tile-parts and does not
  read PPM there. In 164 other images, valid by the text, it reported damage or
  gave wrong samples. Encoding each of them again with one choice changed at a
  time gave two causes:
  - 66 of 477 images in which a component of HT code-blocks has one guard bit.
    Their coefficients fill every bit-plane that the guard bit leaves. The text
    admits these. OpenJPEG read the 63 whose forms it takes, as we do. FFmpeg
    reads all 66 with three guard bits, which the encoder chooses by itself, and
    none with another packet order or precincts of the largest size instead.
  - 98 images with small precincts and RPCL, PCRL or CPRL, for the image or in a
    volume. FFmpeg reads all of them with precincts of the largest size. In 93
    the first precinct of some resolution begins at a multiple of its size past
    the tile's corner, and the text places its packet at that later position
    (B.12.1.3 to B.12.1.5, pages 97 and 98). That is not enough by itself:
    FFmpeg read 178 others with such a precinct. The other five are in RPCL and
    have a tile with a resolution that holds no samples, for which the text has
    no precincts, as have 41 that it read. Which packet it expects there is not
    known to us. OpenJPEG read 88 of the 98 as we do, and refused ten for both
    kinds of code-block in a component.

  It refused 15 others. Thirteen are one component without decomposition levels
  with volumes in a position order; it reads them in LRCP without volumes. Two
  have TLM and tiles in several tile-parts; it reads them with undivided tiles.
  A lone component with separations of its own it returned at another size (23).
- **OpenJPH** refuses derived steps (1910), volumes, PPM and PPT, which it says
  it does not support though it goes on to read some, component transforms over
  unlike levels, and sets of components that its output formats cannot hold
  (1195). It clamps negative samples as it writes them. It refused 66 more, each
  of three components unlike in coding or quantisation, though it read 485 such
  images. OpenJPEG read all 66 as we do.

### Quality layers, raw and in files

A second matrix drew one to six layers for each of 6000 images: a third by
coding passes, a third of target sizes and a third of target qualities, up to
100 samples a side, with every kind of code-block and all else as above. The
encoder refused 19 for their parameters, and our decoder read the other 5981 as
it should. The table counts the images that OpenJPEG and FFmpeg read as we do,
to within one level where a lossless coding is cut short. OpenJPH takes one
layer only and was not asked.

| Code-blocks | Images | OpenJPEG | FFmpeg |
|---|---:|---:|---:|
| Classic alone | 2683 | 2567 | 1677 |
| HT alone, one set each | 967 | 897 | 621 |
| Classic components beside HT ones, one set each | 72 | 38 | 0 |
| Both kinds in one component, one set each | 490 | 0 | 240 |
| Any with HT, several sets declared | 1769 | 131 | 0 |

**No codestream was found wrong** in the first four rows. The refusals and the
samples that differ, 6 images of OpenJPEG and 16 of FFmpeg, have the causes
above, or for OpenJPEG cleanup and refinement passes in different layers. Its
program also gave one image with subsampled components another size, so that it
could not be compared. FFmpeg also refused 82 images in which components of both
kinds stand beside others of one kind, which Part 15 Table A.2 (page 36) does
not rule out. The last row is no evidence for several sets: CAP says that there
may be several, and where OpenJPEG read an image we did not look at whether
there were.

Of these images, 3232 have components that a greyscale or sRGB file can hold.
They were wrapped as 1488 JP2 files and 1744 JPH files, of which 1267 and 1514
have several layers. Either reader gave exactly the same samples for the file as
for the raw codestream, or refused both. FFmpeg was told that the files are JPEG
2000, since it does not recognise JPH by itself.

### Region of interest in other readers

A third matrix drew 1200 classic and 1200 HT images, of up to 16 bits, about
three quarters of them with a region: rectangles, discs or scattered samples.
Our decoder read them all as it should. It also decoded each prefix of six
layers of target sizes, and none had any background before the whole region. In
24000 more images, drawn alike without the other readers, the same held, and a
sixth layer with room for every coding pass completed the whole image.

With classic code-blocks:

- **OpenJPEG** gave the input samples for all 381 lossless components with a
  region and without selective bypass. In prefixes of six layers of a target
  size, with the 5-3 transform, it gave what our decoder gives in 1407 of 1440
  and came within one level in the rest. With the 9-7 transform its greatest
  error against the input was within twice ours for 95 in 100 components with a
  region. The text leaves the point of an interval that a decoder reconstructs
  open. OpenJPEG misreads nearly every component that has both a region and
  selective bypass. The text counts the passes that are never bypassed from the
  first bit-plane of the code-block with a non-zero element (D.6, page 125).
  With a region that is one of the scaled coefficients, and FFmpeg reads these
  components exactly.
- **FFmpeg** gave the input samples for all 219 lossless components with a
  region whose image has one in component 0, and misread 16 of 17 whose
  component 0 has none.

None of the three readers in this survey recovered all regions in HT
code-blocks. OpenJPEG and OpenJPH refuse the image and FFmpeg gives wrong
samples for most. The decoder used for our own checks also reads the
Part 4 codestreams which have them, as [Decoding profiles](decoding-profiles.md)
records.

### What agreement shows

- An OpenJPEG result checks the whole of a codestream but for the forms it
  refuses: geometry, packet order, headers and markers, both transforms and
  both coders. It reads past 16 bits.
- OpenJPEG and OpenJPH count as one reader of HT code-blocks, not two: we have
  not established that their decoders of them are independent. OpenJPH adds a
  second reading of the marker segments, packets and transforms around them.
- Of these three, FFmpeg alone reads components with both kinds of block, and
  provides a second reading of HT blocks alongside OpenJPEG. It reads
  up to 16 bits.
- None of them is known to act on what CAP says of the magnitude bound and of
  heterogeneous headers. Those fields are implemented from the text and
  self-checked. This survey also leaves gaps for several HT sets in a
  code-block, PPT over several tile-parts of a tile, no guard bits at all, image areas that end near
  2^32 - 1, and components above 16 bits with both kinds of code-block or a
  component transform over unlike levels.

Agreement on quantised samples is an observation of these images and not a
bound. At up to 13 bits OpenJPEG came within one level of our decoder, at 14 and
15 within two, and at 16 within five. FFmpeg came within one level at 8 bits,
and at 16 but for three images of up to five. OpenJPH came within one level at
16 bits here but for two images, in which a component of 16 bits beside a deeper
one came back 65535 away in some sample, for a cause not found, where OpenJPEG
was within four; in another set of 400 images it was four levels away in two.
Above 16 bits OpenJPEG's distance grows with the precision, while ours from the
input stays small. Over the quantised components of each precision that keep all
their passes, the median of our greatest difference from the input was 3 to 5
levels at 17 to 27 bits. OpenJPEG's was 5 at 17 bits and about 4200 at 27,
roughly in proportion to the range. Of OpenJPH only the low 16 bits of such
samples could be compared. They agreed in 159 images, the lossless ones among
them exactly.

### The older HT encoder without a rate target

`encode_htj2k` writes one guard bit, so FFmpeg's first cause above applies to
it. OpenJPEG and OpenJPH read all of 4000 random images with one decomposition
level exactly, raw and as JPH. FFmpeg misread 2079 of the raw files, every one
with a sub-band that fills its bit-planes, and none of the 44 without one. It
did not open the JPH files by itself because it takes them for another
container; told that they are JPEG 2000, it gave what it gave for the raw
codestream.

A separate comparison at `610e26c` used the same 14 images on each route,
with one reversible level, cleanup passes alone and no component transform.
At each of 8 and 16 bits it used 2 × 2 greyscale images of black, mid-grey,
one above mid-grey and a full-range checkerboard, a 2 × 2 RGB image of
alternating columns, rows and checks in separate channels, and 33 × 35
textured greyscale and RGB images. The textured samples were the low 8
or 16 bits of `39 * (173*x + 5917*y + 119*x*y + 977*c)` for zero-based
column, row and channel. Emuella, OpenJPEG 2.5.4 and OpenJPH 0.32.0 each
recovered the native samples exactly from all 42 raw streams and their 42
JPH files.

| Route | Exponents | Guard bits | FFmpeg n9.0.2 exact per format |
| --- | --- | --- | --- |
| `encode_htj2k` | Fitted to the image | 1 | 6 of 14 |
| General, explicit guard count | E-10 | 1 | 10 of 14 |
| General, default guard count | E-10 | 3 | 14 of 14 |

FFmpeg automatically recognised all 42 raw streams and none of the 42 JPH
files. Selecting `-f j2k_pipe` gave the same results on both formats as
automatic detection on raw input. Every sample mismatch came with a decode
diagnostic. The two textured images at both precisions failed even with E-10
and one guard bit. FFmpeg read the black images correctly even when their
LL coefficients used every available plane. For readers with this
limitation, use the general encoder with its default guard bits. These
observations concern the tested builds and images.

The [reduced comparison](ht-interoperability.md) holds the cleanup bytes
fixed while varying the available planes and the exponent and guard split.
The FFmpeg difference already occurs at zero levels. With seven planes it
recovered −64 but missed −65. The same probe distinguishes several sets
from a single set split across layers.

## Time and memory

The observations below predate sharing wavelet lines in the general encoder.
They describe the earlier serial transforms. For the current scheduling and
storage rules see [Threading](#threading) and [Limits and storage](#limits-and-storage).
The allocation meter tracks live allocations separately from the caller's
preallocated output. Process resident memory can also include input data,
thread stacks, allocator overhead and other runtime storage.

Observed on 2026-12-24 on an AMD Ryzen 9 9950X3D with Rust 1.99, optimised, on
one core and one thread. Each time is the least of five encodes of a generated
image with slopes, edges and a little noise, 2048 samples a side for the first
six rows and 1024 for the rest. Other work ran on the host, so differences of a
few per cent are not evidence. Memory is the most that the encode allocated at
once, its output included and the image not. The bounded encoders are those of
[the same inputs](supported-profiles.md#i-want-to-encode-an-image), which keep
their requests.

| Image and coding | Bounded, ms | General, ms | Bounded, MiB | General, MiB |
|---|---:|---:|---:|---:|
| 8-bit grey, two levels, classic | 270 | 292 | 18.3 | 19.2 |
| The same with selective bypass | 237 | 254 | 18.4 | 19.2 |
| 8-bit RGB, two levels, classic | 829 | 899 | 56.0 | 51.2 |
| The same with selective bypass | 782 | 836 | 56.3 | 51.2 |
| 16-bit grey, two levels, classic | 586 | 603 | 26.9 | 28.4 |
| The same with selective bypass | 370 | 388 | 26.8 | 28.5 |
| 8-bit grey, no levels, classic | 60 | 65 | 6.8 | 5.6 |
| 8-bit grey, no levels, HT | 12 | 16 | 9.8 | 5.5 |
| 8-bit grey, two levels, HT with 9-7 | 220 | 36 | 13.2 | 12.0 |
| 16-bit grey, two levels, HT with 9-7 | 244 | 38 | 13.2 | 12.0 |

Sizes were within 36 bytes of each other, but in the last two rows. There the
bounded encoder searches for the best steps at a rate, and the general one is
given steps that yield as many bytes, so those times show what the search costs
and not a faster coder. Built with the `parallel` feature the bounded lossless
encoder shares its transform and code-blocks among all cores and took 32 ms for
the first row on 32 hardware threads.

The same 8-bit grey image took the general encoder 134 ms in HT code-blocks
with cleanup passes alone, 187 ms with refinement passes and 344 ms with both
kinds, and the RGB one 406, 565 and 1051 ms. Limits, cancellation, threads and
all that came after them cost no time that these runs can tell: the encoder as
it was before them was within four per cent in all twelve cases of coder and
image.

More threads on an image of one tile, in ms:

| Image and coding | 1 | 2 | 4 | 8 |
|---|---:|---:|---:|---:|
| 8-bit grey, classic | 286 | 191 | 137 | 124 |
| 8-bit grey, HT cleanup | 129 | 113 | 97 | 95 |
| 8-bit grey, both kinds | 338 | 216 | 160 | 125 |
| 8-bit RGB, classic | 896 | 598 | 444 | 376 |
| 8-bit RGB, HT cleanup | 417 | 353 | 316 | 289 |

In those runs the transforms of a tile used one thread, leaving about 90 ms
of the grey image and 280 ms of the RGB one outside the shared work. Eight
threads held 2 to 17 per cent more memory than one at 8 bits, and 24 to 30 per
cent more at 16.

A grey image of 4080 samples a side took 958 ms in classic code-blocks and
322 ms in HT ones with tiles of 510 samples, and 1218 and 588 ms with its 65025
tiles of 16. That is about four microseconds a tile, some of it for smaller
code-blocks, and its memory stayed at 20 MiB. Dividing tiles into tile-parts,
which plans the packets of each tile twice, added at most four per cent with
16384 tiles or 65536 precincts of one code-block. In a profile of those runs no
function that plans packets or recomputes the geometry of a tile-component held
one per cent of the samples. Neither is thus worth a cache.

A grey image of 17000 samples a side, 289 million in all, was encoded whole and
in tiles of 1024 in both kinds of code-block. Our decoder refuses to decode that
many samples at once. Regions of 700 by 500 at two corners, the centre
and one more place came back exactly from all four codestreams.

## Stages

| Stage | Adds |
|---|---|
| 1 | One tile, one layer, reversible 5-3, classic code-blocks (implemented) |
| 2 | Irreversible 9-7 and its component transform; derived and expounded quantisation with caller-set steps; guard bits 0 to 7 (implemented) |
| 3 | Image and tile origins, tile grids, precincts, tile-parts by resolution or component (implemented) |
| 4 | Progression order changes, SOP, EPH, COM, TLM, PLT, PPM and PPT (implemented) |
| 5 | COC, so that components may differ in transform, levels, code-blocks and precincts; every classic code-block style, with its terminations (implemented) |
| 6 | HT code-blocks with cleanup and refinement passes, CAP and Rsiz (implemented) |
| 7 | Classic and HT code-blocks in one component (implemented) |
| 8 | The facade API, limits, cancellation, threads and a round-trip fuzz target (implemented) |
| 9 | Quality layers by coding passes for classic code-blocks, with the length and the worth of each pass (implemented) |
| 10 | Quality layers of a target size for classic code-blocks (implemented) |
| 11 | Quality layers of a target quality for classic code-blocks (implemented) |
| 12 | Three guard bits for HT code-blocks, QCD with the steps that the component with the most levels needs, a wider black-box matrix, and time and memory beside the bounded profiles (implemented) |
| 13 | Quality layers of every kind for HT code-blocks and for both kinds in one component (implemented) |
| 14 | Regions of interest by maximum shift, for either transform, every kind of code-block and every way to fill layers (implemented) |
| 15 | The 2K and 4K digital cinema profiles (implemented) |

The extensions of Part 2 have [stages of their
own](part2-encoding.md#the-model). The core crate's [file
writer](file-writing.md) adds containers.