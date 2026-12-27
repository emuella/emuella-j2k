# Part 2 encoding

Status: the [general encoder](general-encode.md) writes the non-linear point
transforms, the irreversible array-based decorrelation of components, the
variable DC offsets, the variable deadzones, the trellis coded quantisation, the
arbitrary decomposition, the symmetric wavelet kernels and the bypass start of
ISO/IEC 15444-2:2023, as raw J2K and HTJ2K codestreams. They are implemented from
the text and self-checked. The [independent comparisons](part2-qualification.md)
identify the specific exchanges verified with other implementations.

An image encoded without them is as before: the codestream is one of Part 1 or
Part 15, byte for byte what the encoder wrote before it knew Part 2.

Clauses and pages are those of ISO/IEC 15444-2:2023, PDF pages, retrieval
revision `cfb91bb6371f797e23b4a589faa555746fef4be6`, unless Part 1 is named. The
code is `general_encode/part2.rs` in `emuella-j2k-codestream`, with the
component stages in `arrays.rs`, the arrays derived from an image in
`decorrelation.rs`, the trellis in `trellis.rs`, the decompositions and kernels
in `decomposition.rs` and their transform in `wavelet.rs` beside it. The raw
passes are those of `emuella-j2k-tier1`.

## The model

The caller describes the *inverse* of what the encoder does, because that is
what a codestream holds: the curve that the decoder applies, the offset that it
adds, the arrays and kernels that it uses. The encoder derives its forward step
from those and never writes a parameter that the caller did not give. It has no
defaults and no presets. One function outside the encoder, which a caller may use
or not, [derives arrays from an image](#arrays-from-the-image).

`GeneralEncodeMarkers::part2` is a `GeneralEncodePart2`. It is empty by default.
Its fields hold what is said once for all components, such as DC offsets and the
bypass start, and
`components` has one `GeneralEncodePart2Component` for each component, or none.
Everything is borrowed from the caller. Every type is `#[non_exhaustive]` and
built from a constructor or `Default` and `with_` methods, so a later extension
is a new field.

An encoder runs these steps. A step without an extension is that of Part 1.

| Step | Extension of Part 2 | Text | State |
|---|---|---|---|
| 1. Samples to coded samples | Non-linear point transform | Annex K | Written |
| 2. Between components | [Irreversible array decorrelation](#component-stages), in stages, with offsets | Annex J | Written |
| 3. Level shift, without step 2 | Variable DC offset | Annex B | Written |
| 4. Wavelet transform | [Arbitrary decomposition](#decompositions) | Annex F | Written |
| 4. Wavelet transform | [Whole-sample symmetric kernels](#kernels) | Annex G | Written |
| 5. Quantisation | Variable deadzone | Annex C | Written |
| 5. Quantisation | Trellis coded quantisation | Annex D | Written |
| 6. Code-blocks | [Start of the arithmetic coding bypass](#bypass-start) | Annex P | Written |

The steps are apart, and each extension replaces one. What crosses from one to
the next is a plane with a depth and a sign:

- The **decoded** depth is that of the caller's samples, and of what a decoder
  returns.
- The **coded** depth is what a point transform makes of it, and what SIZ
  declares. The component transform, step sizes, guard bits and weights for rate
  control go by the coded depth and never by the decoded one.
  `GeneralEncodeStep::derived_for_size` takes it too, and its size is then in coded
  values.
- With component stages SIZ declares the components of the codestream, whose
  number and depths [follow from the arrays](#depths), and CBD the coded depths
  of the image's.

Four rules hold for every extension.

1. **Signalling follows use.** `Rsiz` has bit 15 and the bit of an extension
   only when the codestream uses it, and no Part 2 marker segment is written
   without need. An extension that is left out, and a deadzone whose
   adjustments are all zero, count as no use. Every other parameter that a caller
   gives counts as use, even one that changes no sample, such as a table that
   returns its input.
2. **A combination without a rule is refused** by the name of its parameter,
   before any sample is read. That holds for what the text excludes, for what it
   leaves open, and for what this decoder does not read.
3. **Rate control counts errors in the image.** A target of size or quality is
   refused where the encoder cannot weigh an extension's error in the samples
   that a decoder returns.
4. **What the caller supplies is bounded.** The count of parameters and the work
   for each sample are limited, the storage is [counted as working
   bytes](#bounds), and every loop over samples reads the stop flag.

These extensions are decoded or refused, and are not planned for encoding:
visual masking, precinct-dependent quantisation, precinct lengths, the
dependency, reversible and wavelet-based component transforms, and what [Part 2
signalling](part2-signalling.md#not-decoded) lists as not decoded.

## Point transforms

`GeneralEncodePointTransform` belongs to a component.

| Variant | Decoder's transform | Decoded component | Coded component |
|---|---|---|---|
| `Gamma` | A power function with a linear piece near zero (Equations K-2 to K-5, pages 147 and 148) | 1 to 32 bits, unsigned | 1 to 27 bits, unsigned |
| `Table` | Straight lines between 2 to 8,192 values of 1 to 32 bits (Equations K-6 to K-9, pages 148 and 149) | 1 to 32 bits, either sign | 1 to 27 bits, either sign |
| `SignMagnitude` | Two's complement from sign-magnitude (page 150) | 1 to 27 bits, either sign | The same |

Gamma parameters are the 24-bit numbers that the marker segment holds, and a
table's limits and values its 32-bit ones, so nothing is rounded on the caller's
behalf.

### The forward direction

The text gives the decoder's transform only. The encoder inverts exactly what
this repository's [decoder](part2-point-transforms.md) computes, with its
rounding and clipping, and not the equations in real numbers. For a sample `x`
and the decoder's function `f` from coded values to samples:

- if some coded values give `x`, the encoder codes the middle one, or the lower
  of two in the middle;
- if none does, it codes one that gives the nearest sample. That is the first
  coded value that gives a greater sample, or, unless that is strictly nearer,
  the last one that gives a smaller sample.

So a sample that the curve can give comes back unchanged when the component is
coded without quantisation, and any other comes back as the nearest that the
curve can give. The middle value leaves the most room for quantisation errors on
both sides. That does not hold for the lowest and the highest sample, where the
decoder clips an error that leads out of the range: the value at the end of the
range would leave more room than the middle one, which the encoder codes there
too. On a straight line from 11 bits to 8, an error of three coded values leads
from the middle one to another sample at the ends, and none of fewer than four
elsewhere.

The search needs an `f` that never falls. A table must therefore not fall, and
the second piece of a gamma curve must not start below the end of the first.
Neither rule is one of the text: a decoder may read curves that this encoder
refuses to write.

### Errors

A decoder applies `f` last. If it reconstructs a coded value `y` as one between
`y - e` and `y + e`, the sample lies between `f(y - e)` and `f(y + e)`, with
both arguments kept within the coded range. An error of quantisation is
therefore multiplied by the slope of the curve, which can be large near the end
of a gamma curve, and the encoder does not choose steps to suit it.

A sign-magnitude conversion of a signed component is not such an `f`: it jumps
at zero, where the coded values just below stand for the lowest samples. An error
that takes a coded value across zero changes the sample by up to the whole range.
This is why that conversion suits samples that hold a sign and a magnitude, whose
own value then errs no more than the coded one.

## DC offsets

`GeneralEncodeDcOffsets` has one offset for each component, in one of the four
types of the DCO marker segment: unsigned 8-bit, signed 16-bit, 32-bit or 64-bit
floating point. The encoder subtracts it from the coded samples before the
component transform (Equation B-3, page 54). It takes the place of the Part 1
level shift, so an unsigned component with an offset of zero is not shifted at
all, and a signed component, which Part 1 leaves alone, is shifted too.

An offset must be finite. It must be whole for a component without quantisation,
since the 5-3 transform takes integers. The text recommends integers without
requiring them (page 54). Fractions reach the 9-7 transform unrounded.

A sample less its offset must fit a signed component of 27 bits. It can be
larger than any sample of its depth, so the encoder adds a guard bit for each
doubling of the range that it needs. Under the component transform all three
components get the most that one of them needs. A component has at most seven
guard bits and 30 magnitude bit-planes. Where the offset needs more, or the
caller sets fewer, coefficients that do not fit are refused as
`MagnitudeOverflow` and never wrapped.

## Component stages

`GeneralEncodePart2::component_stages` lists the stages that a decoder runs
(J.2, pages 130 to 136), the first of them on the components of the codestream
and the last to make those of the image. A `GeneralEncodeComponentStage` holds
`GeneralEncodeComponentCollection`s, which each have:

| Field | Content |
|---|---|
| `inputs` | The components that go in, by their index in what the stage before made, or in the codestream |
| `outputs` | The components that come out, by their index in what the stage makes |
| `array` | The weight of each input in each output, row by row, or `None` for ones on the diagonal |
| `offsets` | What is added to each output, or `None` for nothing |

Output `i` is the sum over the inputs `j` of `array[i][j]` times the input, plus
`offsets[i]` (Equation J-2, page 137). An input that the stage before did not
make is null, which is zero. Both arrays are a `GeneralEncodeArray` of one of
the four types of Table A.33 (page 42): signed 16-bit or 32-bit integers, or
32-bit or 64-bit floating point. That type is the one written.

The codestream has as many components as the first stage takes in: as many as
the image, or fewer. In its description of the image the caller still gives the
image's planes. Everything that says how a component is coded, which is its
quantisation, guard bits, coding, region of interest, deadzone and trellis, is
instead taken from the entry of the same index for the component of the
*codestream*. Point transforms stay with the components of the image, and are
undone after the stages.

### The forward direction of the stages

The encoder multiplies the stages into one matrix `A` and one offset for each
component of the image, and codes `x = B (y - o)` for the image `y`, where `B`
is the inverse of `A`. With fewer components in the codestream than in the image
`B` is the left inverse by least squares, which makes the image that is nearest
to the caller's in the sum of squared errors of all components. Arrays that the
caller gets from elsewhere need not be orthogonal, and components that no array
joins are inverted apart.

`B` must exist and be close: arrays are refused where the `f64` arithmetic of
both directions together could move a sample by more than 1/64. An integer or an
offset is never rounded on the caller's behalf, and between the matrix and the
quantiser there is no rounding: the 9-7 transform gets the products as they are.

### Depths

A component of the codestream is signed. Its depth is the least, from 1 to 27
bits, that holds everything that the arrays can make of samples of the image's
depths, and does not depend on the samples. `general_encode_component_depths`
tells the depths without encoding. A step (`GeneralEncodeStep`) is relative to
the depth, so a caller who wants a step of one absolute size in every component
adds the difference in depth to its exponent, or gives each of these depths to
`GeneralEncodeStep::derived_for_size`.

One value may be past the depth: where the highest that the arrays can make is
just half the range, such as 128 in eight bits, whose highest is 127, it does
not take another bit. This project's decoder clips nothing before the image and
gives it back, and one that clips the components of the codestream to their
depth would lose up to one there.

Offsets matter here. The mean of each component of the image, or half its range,
centres the samples on zero, as the level shift of Part 1 does, which stages
have not. Without offsets the depth is up to a bit more.

### Arrays from the image

`general_encode_decorrelation` derives the arrays of the Karhunen-Loève
transform for up to 256 components of an image: the eigenvectors of their
covariance matrix as the columns of an array, the one of most variance first,
and the means as offsets. The components that they make have no correlation. It
returns 32-bit floating point for `GeneralEncodeDecorrelation::collection`, and
the variance of every decorrelated component, by which a caller can choose how
many to keep. The mean squared errors of the image's components add up to the
variances of those left out, and what quantisation adds.

The covariances are sums of whole numbers in 128 bits over every sample, so that
the arrays are the same for any number of threads. The text gives arrays as
input alone and says nothing of their origin.

### Errors of the stages

If the components of the codestream miss by at most `e[j]` each, component `i`
of the image misses by at most the sum over `j` of `|A[i][j]| e[j]`, and 1/64
more for the arithmetic, before a decoder rounds it to an integer. For
independent errors the squared error of component `i` is the sum of `A[i][j]^2`
times theirs. The columns of a Karhunen-Loève transform have a length of one, so
that the squared errors of all components of the image add up to those of the
codestream's.

Where that largest error is less than 1/2 the image comes back exactly. That
takes steps well below 1, and more bytes than integers alone would. Coding of
those needs the reversible transforms of Annex J, which are not planned.

### Rate control with stages

Sizes and qualities are those of the image. An error in component `j` of the
codestream counts in every component of the image with the square of its weight
there, and in fractions of that component's range. Errors in unlike components
are taken to be independent, which [holds as for wavelet
coefficients](general-encode.md#what-a-coding-pass-is-worth): well for noise and
fine steps, and less for smooth images at coarse ones, where errors that go
together may take from one another or add up.

On three components of 128 by 128 samples, of 8 and 10 bits, targets of 20 to 45
dB were met within these limits. The orthogonal array turns two components by 45
degrees. The uneven one mixes all three with weights of 0.2 to 3.

| Image | Orthogonal array | Uneven array |
|---|---|---|
| Noise | -0.01 to +0.47 dB | -0.01 to +0.57 dB |
| Smooth, no wavelet | +0.01 to +0.41 dB | -0.05 to +0.23 dB |
| Smooth, four levels | +1.2 to +3.3 dB | +1.2 to +6.9 dB |

A target of quality is refused where the codestream has fewer components than
the image, because the encoder does not count what they leave out. Sizes are
admitted.

## Deadzones

`GeneralEncodeDeadzone` belongs to a component, which must have quantisation
(C.1, page 55). `Derived` is one adjustment for every sub-band and `Expounded`
one for each. The adjustment `n` is the 16-bit integer of the marker segment.
The quantiser of Equation C-4 (page 55) gives a coefficient of `m` steps the
index `floor(m + n / 2^15)`, or zero if that is negative, with the sign of the
coefficient. The bin of index zero reaches `1 - n / 2^15` steps to either side.
Every other bin is one step wide.

| Steps | Deadzone | Style of QCD or QCC (Table A.12, page 32) |
|---|---|---|
| Derived | `Derived` | 3 |
| Expounded | `Derived` | 4 |
| Expounded | `Expounded` | 5 |
| Derived | `Expounded` | None: refused |

### Errors

Our decoder reconstructs a non-zero index at the middle of its bin and zero at
zero. A coefficient of a sub-band therefore misses by at most half a step
outside the zero bin and by less than `1 - n / 2^15` steps inside it, whichever
is more. A sample's error is at worst the sum of those over the sub-bands, each
weighted by the synthesis filters' responses, as for [Part
1](general-encode.md#quantisation-and-its-error), where `n` is zero. Another
decoder may reconstruct elsewhere in the bin.

## Trellis coded quantisation

`GeneralEncodePart2Component::trellis` turns it on for a component, which must
have quantisation (D.1, page 57). There is nothing else to set: the steps are the
caller's, derived or expounded, and the codestream names them as it does without
a trellis (Equation D-1, page 58).

A code-block is quantised in the scan of Part 1 D.1 from state 0 (D.2, page 58).
Each state has one of two quantisers. The values of either are a whole step apart,
but for the one that is half a step from zero, and those of the two together half
a step. The parity of an index decides the next state. The text leaves the choice
of indices to the encoder and gives a method without requiring it (D.3, pages 59
and 60). This one keeps, for each of the eight states, the best way into it, and
so finds the indices whose values have the least sum of squared errors over the
code-block. It does not weigh the bits that they take.

With HT code-blocks the encoder writes the cleanup pass of the last bit-plane.
`GeneralEncodeHtPasses::Refinement` would replace that pass, without which a
decoder cannot follow the states, so under one layer or layers by coding passes
it has no effect on such a component. Under layers of a target size or quality the
refinement passes of the higher bit-planes are there to choose, as without a
trellis.

### Errors of a trellis

Lengths here are in signalled steps. Our decoder places a coefficient [as Annex D
has it](part2-trellis-quantisation.md#readings-of-the-text): on the value of its
index, or an eighth of half a step nearer to zero for the smallest ones.

- With every coding pass, a coefficient misses by at most 17/16 of a step. That is
  more than the half step of the Part 1 quantiser, because a state may lack the
  nearest value. On average it is less: over uniform noise the mean squared error
  is about 1 dB below that of the Part 1 quantiser of the same step.
- Where the sub-band's bit-planes have no index for the value that the trellis
  would take, at the end of the range of the Part 1 quantiser, the largest that
  they have serves, and a coefficient can miss by 41/16 of a step. With the two
  or more guard bits that the encoder mostly declares by itself, no sample's
  coefficients come near there. A coefficient that the Part 1 quantiser could not
  hold is refused as `MagnitudeOverflow`.
- Without the last coding pass the states are lost. A decoder then reads the index
  as that of a quantiser of twice the step (D.4.2, pages 62 and 63), and a layer
  that ends there has the error of that one or worse.

### Rate control

Layers of a target size or quality go with a trellis. The error of each coding
pass is that of the reconstruction above: the approximate one for every pass but
the last, and the full one, with its offsets, for that. Regions of interest are
scaled down first. The measure is an exact sum of squares of the coefficients, in
units of 1/256 of half a step, and is weighed in the image as [without a
trellis](general-encode.md#what-a-coding-pass-is-worth), since the inverse
transforms are the same.

The last pass of a code-block takes away far more error than its bits would
suggest. The search sees that, and layers tend to end before the last bit-plane or
after it.

### When it pays

A trellis at a given step gives a larger codestream than the Part 1 quantiser at
that step, and a better image, so the two compare only at equal sizes. The image
here has 1,024 by 768 samples of 12 bits, made of noise in octaves, edges and
fine grain, and was coded with 9-7, five levels and derived steps. The numbers are
the dB that the trellis gained or lost against the Part 1 quantiser at the same
size, in one layer:

| Bits a sample | Classic | HT, cleanup alone |
|---|---|---|
| 2.4 to 2.9 | +1.4 | +1.2 to +1.5 |
| 2.2 | +1.1 | +0.3 |
| 1.5 to 1.9 | +0.5 to +0.8 | -1.0 to -0.6 |
| 0.8 to 1.1 | -0.1 to +0.5 | -0.8 |
| Below 0.6 | -0.4 to -1.6 | -0.1 to -0.7 |

So the gain is one of fine steps. At coarse ones most coefficients fall in the
Part 1 quantiser's zero bin, which is two steps wide, and the trellis, which looks
at errors alone, spends bits on them.

A target that cuts deep into the bit-planes loses the gain as well. With the
finest steps of that table's image, whose every pass took 3.6 to 3.9 bits a
sample, targets of 1 to 3 bits gave an image 0.4 to 3.7 dB worse than the Part 1
quantiser did with the same steps and targets. A caller who wants a trellis at
some size should choose steps that come near to it with every coding pass, and
use a target for what is left. The encoder does not choose steps, and the text's
own method for that (D.5, pages 63 to 66) is not implemented.

## Decompositions

Part 1 splits the lowest band of a component into four at each decomposition
level. `GeneralEncodePart2Component::decomposition` says otherwise, level by
level from the finest on, with three lists:

| Field | What it says |
|---|---|
| `splits` | The first split of each level: both ways, or `Horizontal` or `Vertical` alone. There are as many as the component's `decomposition_levels` |
| `depths` | How often each level splits at most, 1 to 3. The last one holds for the levels after it, and an empty list means once |
| `structure` | The splits below the first ones, for every part but the lowest band, or an empty list to split each part both ways to the depth of its level |

`structure` is read as a decoder reads it. The parts of a split come from the last
to the first, and the parts of a part at once after it. A level that uses the list
up is followed by one that reads again what that level read, so one level's
splits can serve all. A list that ends inside a level, or that no level uses up,
is refused.

`Horizontal` transforms the rows and halves the width. A level that splits one way
leaves the size in the other direction as it was, so the resolution levels of such
a component shrink unevenly.

Expounded steps and deadzones need an entry for each sub-band.
`GeneralEncodeDecomposition::sub_band_gains` gives the base-2 logarithm of the
gain of each in codestream order, and so their number: one for each high-pass
halving that led to it. A step with an exponent of the component's depth plus that
gain, and no mantissa, is one unit of the samples.

These rules follow from the text:

- Derived steps need sub-bands that are each a whole number of levels deep, the
  lowest one as deep as there are levels (F.2.5, page 78, and Part 1 Equation
  E-5). A split of one direction mostly breaks that, and a further split both ways
  does not. The exponent derived for each sub-band must lie in 0 to 31.
- A precinct may not be smaller than two to the depth of its level, in samples of
  the resolution level (F.2.4, page 75).
- In a direction that a level leaves whole, a code-block must be smaller than its
  precinct. The text does not say whether such a precinct still bounds the
  code-block at half its size, and with a smaller code-block it does not matter.
  This decoder refuses the same case.

A component whose lists come to the decomposition of Part 1 is coded as that, and
nothing in the codestream names its lists.

## Kernels

`GeneralEncodePart2Component::kernel` puts a caller's filter in the place of 5-3 or
9-7. It holds the lifting steps of the *decoder*, in the order of the ATK marker
segment. A decoder takes them from the last to the first. The encoder does what
undoes that: the first to the last, each with the opposite sign (G.3, pages 99 and
100). Samples beyond the ends of a line are mirrored, as often as a long filter
needs.

A **reversible** kernel has whole numbers: for each step an exponent, a residue and
the coefficients. Each sum is divided by a power of two and rounded down, in the
encoder as in the decoder, so that the samples come back exactly, whatever the
steps are. It goes with a component without quantisation.

An **irreversible** kernel has real numbers and the factor `K`, and goes with
quantisation. The codestream holds them in 32 bits if that changes none, and
otherwise in 64 bits. The encoder computes in 64 bits, as for 9-7.

G.2.1 (pages 96 and 97) ties the numbers of a kernel together: a constant image must
leave the low-pass band at the same level. The encoder checks that as the decoder
does. A reversible kernel must meet it to one part in 10^9, which is for the
rounding of the check. For an irreversible one the gain
that its steps give may miss `K` by one part in 1,024. A kernel that does not meet
it is refused, and never mended.

The transforms of Part 1 between components go with kernels: the reversible one
where the first three components have none or reversible ones, and the other where
they have quantisation. The three may differ in kernel and decomposition.

### Weights and guard bits

The error of a coefficient in the image depends on the sub-band's filters. For the
transforms of Part 1 the encoder [adds up their
waveforms](general-encode.md#what-a-coding-pass-is-worth). Here it does the same for
any lifting steps and any sequence of low-pass and high-pass halvings, in each
direction apart:

- It runs the decoder's steps on a single coefficient, which gives the waveform of
  one halving.
- The energy of the waveform of several is found halving by halving, from the
  products of the finer one with itself at each distance. For the kernel and
  decomposition of Part 1 the weights equal those for Part 1.
- The energies of the two directions multiply, and the square of the step does.

The result holds away from the edges of a tile and leaves rounding out, as for Part
1. Targets of size work with any decomposition and kernel. Targets of quality are
refused where a reversible component has either, because the encoder's allowance for
the decoder's rounding is measured for 5-3 alone. With quantisation, the test of
targets of quality takes one textured image, on which it allows 0.3 dB less than was
asked and 0.8 dB more. Other images can miss by more, as [for
stages](#rate-control-with-stages).

A kernel can also make coefficients that are larger than its samples. The encoder
runs the forward steps the same way for the most that a coefficient of each sub-band
can be, adds a little for rounding, and declares as many guard bits as the worst
sub-band needs, if that is more than the two or three of [any
component](general-encode.md#exponents-and-guard-bits). A coefficient that still has
no bit-plane, because a component has only seven guard bits, or because it leaves 32
bits, is refused as `MagnitudeOverflow`.

### Errors of a kernel

With every coding pass and without quantisation a component comes back exactly. Else
each coefficient errs by up to half a step, or by what the coding passes that are left
out would have told, and a kernel passes that on as its synthesis filters do. Large
coefficients magnify: the text allows a kernel that turns an error of one into
thousands within a few levels. The encoder does not refuse a reversible one, since
nothing is lost where no pass is left out. But this decoder [refuses a
codestream](part2-symmetric-kernels.md#refused-by-name) whose reversible synthesis
leaves 32 bits, which can happen when layers leave out passes of samples of many bits
under such a kernel. Another decoder may wrap.

An irreversible kernel is refused where its numbers go so far beyond the samples that
a decoder's arithmetic may not hold them. This one reconstructs components of up to 16
bits in single precision. These are the bounds, which its synthesis keeps within the
range of that:

- One halving of the synthesis, at any step, makes at most 2^20 of coefficients of one.
- The energy that a unit coefficient of any sub-band gives the image is at most 2^40 for
  each sample that the coefficient covers.
- No coefficient is over 2^62 times what the gain of its sub-band allows for samples of
  the same size.

They are the encoder's own and wide: a kernel within them can still turn an error of
one into a million.

## Bypass start

`GeneralEncodePart2::bypass_start` moves the place where the code-block style
`GeneralEncodeCodeBlockStyle::BYPASS` starts to write raw bits (Annex P, pages 402 and
403). In Part 1 the significance propagation and magnitude refinement passes are raw
from the fifth bit-plane of a code-block on, counted from the one with its most
significant bit. `GeneralEncodeBypassStart` names the second, the third or the fourth
instead. `None` is the place of Part 1, and then nothing of Part 2 is written.

The codestream says it once, so it holds for every tile and every component whose
code-blocks have the style. The style is the caller's, for each component. HT
code-blocks cannot have it, and a start without any code-block to use it is refused.

The segments of a code-block divide [as in Part 1](general-encode.md#code-block-styles),
but for the first one, which has three passes fewer for each bit-plane that the start is
earlier. What a start changes is bytes and time alone. The coefficients are those of the
same passes without it, so the errors, the weights for rate control and the magnitude
bit-planes stay, and layers of every kind go with it.

Raw bits take less time and are not compressed, which costs bytes where the image has
any order at that bit-plane. In bit-planes of noise it can save some, since the
arithmetic coder has nothing to learn there. These are the sizes and times on a slope of
12 bits with five bits of noise, 2,048 samples on each side, on one thread:

| Start | Without quantisation | With it | Without it, each pass ended | Target of 1 MiB, without it |
|---|---|---|---|---|
| Fifth bit-plane, Part 1's | 2,897 kB, 93 ns a sample | 2,055 kB, 88 ns | 2,917 kB, 122 ns | 138 ns |
| Fourth | 2,883 kB, 82 ns | 2,040 kB, 79 ns | 2,898 kB, 110 ns | 128 ns |
| Third | 2,890 kB, 68 ns | 2,049 kB, 66 ns | 2,902 kB, 93 ns | 115 ns |
| Second | 2,919 kB, 62 ns | 2,072 kB, 61 ns | 2,928 kB, 87 ns | 109 ns |

## Signalling

| Field | Value |
|---|---|
| `Rsiz` (Table A.2, page 27) | Bit 15, with bit 0 for DC offsets, bit 1 for deadzones, bit 2 for a trellis, bit 5 for a decomposition, bit 7 for a kernel, bit 8 for component stages and bit 9 for point transforms. With a bypass start, which has no bit of its own, and with HT code-blocks also bit 14, which goes with CAP |
| CAP (A.3.13, page 51) | With a bypass start: the bit of Part 2 in `Pcap` and `Ccap^2`, with its bit for the extensions of the block coder. With HT code-blocks: as for Part 15 without extensions, but for bit 11 of `Ccap^15`, which is set where a tile-part header has a COC. `Ccap^2` comes first |
| Scod and SXcod in COD (Tables A.5 and A.11bis, pages 28 and 30) | With a bypass start: bit 5 of Scod, and SXcod with the start at the end of the segment, after any precinct sizes. COC has no such field |
| SIZ depths | The coded ones, or with component stages those of the codestream's components, all signed |
| SGcod (Table A.8, page 29) | 2 for its component transform, array-based, with component stages |
| Levels in COD and COC (Tables A.7 and A.9, pages 28 to 30) | 128 plus the index of a DFS marker segment where first splits differ from those of Part 1. Otherwise their number |
| Transform in COD and COC | The index of an ATK marker segment for a component with a kernel. Otherwise 0 or 1 |
| DFS (pages 36 and 37) | One for each distinct list of first splits, with an 8-bit index from 1 to 15 |
| ADS (pages 37 and 38) | One for each `depths` and `structure` that differ from the others, from index 1 |
| COC in the header of each tile's first tile-part | One for each component that has an ADS, whose index plus 128 stands for the levels. Its other fields are those of the main header |
| ATK (pages 38 to 40) | One for each kernel that differs from the others, from index 2, with 8-bit or 16-bit integers or 32-bit or 64-bit floating point, whichever is the first that holds all its numbers |
| CBD (pages 40 and 41) | With component stages: the number of the image's components and their coded depths, once where all are alike |
| MCT (pages 41 and 42) | One for each array and each set of offsets that differs from the others of its kind, with its elements in the type given. Longer ones go on in further segments |
| MCC (pages 43 to 45) | One for each stage, or more where it is long, numbered from 1 in the order given. Component indices take one byte, or two where one is over 255 |
| MCO (page 46) | One, with the stages in order |
| DCO (pages 34 and 35) | One, in the main header, for all components |
| NLT (pages 46 to 48) | In the main header: one for all components where they share transform, depth and sign, and otherwise one for each that has a transform. It has the decoded depth and sign |
| QCD and QCC (page 32) | An entry for each sub-band of the component where steps are not derived. An extended style where the component has an adjustment other than zero: 3 to 5, as [above](#deadzones). With a trellis 9 for derived steps and 10 for expounded ones, whose steps are written as in styles 1 and 2. Otherwise a Part 1 style |

The encoder keeps the compact `Sdfs` of Equation A-2. This preserves existing
codestream bytes and gives a length of four bytes plus the packed splits.
The indices also fit the range of Table A.25, which assigns the field 16 bits.
The [reader accepts both widths](part2-signalling.md#dfs-index-width) when
unambiguous. This choice settles [issue 351](https://github.com/emuella/emuella-j2k/issues/351)
for Emuella while the two readings remain in conflict.

DFS, ADS and ATK, then CBD, MCT, MCC and MCO, or else DCO, and then NLT stand in the
main header between the marker segments of quantisation and regions and those of
progression, comments and pointers. The parameters are the same for every tile,
though a tile must name its ADS itself.

## Refused by name

| Parameter | Refused | Reason |
|---|---|---|
| `part2` | A count of `components` other than zero or that of the image | |
| `part2` | Any extension under a digital cinema profile | A profile of Part 1 has its own `Rsiz` |
| `part2` | Any extension in `encode_general_file` or `Mj2Writer::encode_frame` | A JP2, JPH or Motion JPEG 2000 file holds a codestream of Part 1 or Part 15. `wrap_codestream` and `write_frame` refuse a finished one as `Unsupported` |
| `quality_layers` | Layers of a target size or quality beside a point transform or a deadzone | Rule 3: the weights do not include the slope of a curve or the wider zero bin. Layers by coding passes, and one layer with everything, are admitted |
| `quality_layers` | Layers of a target quality beside a decomposition or a kernel in a component without quantisation | [Weights and guard bits](#weights-and-guard-bits) |
| `quality_layers` | Layers of a target quality with fewer components in the codestream than in the image | [Rate control](#rate-control-with-stages) does not count what is left out |
| `component_stages` | Arrays without an inverse, or too far from one that is close | [The forward direction](#the-forward-direction-of-the-stages) |
| `component_stages` | More components in the codestream than in the image | Many codestreams would make one image, and `B` is not defined |
| `component_stages` | A collection without inputs or outputs, an array or offsets of another size, elements that are infinite or not a number | Pages 42 to 45 |
| `component_stages` | A component that a stage has and no collection takes, two collections that make one component, a component that a stage makes and the next has no place for, a component of the image that the last stage does not make or that is made of nothing | J.2.2 and J.2.3, pages 132 to 136 |
| `component_stages` | Components of unlike sampling in one collection, or joined through several | J.2.3, page 134 |
| `component_transform` | Beside component stages | Table A.8 (page 29) names one or the other |
| `dc_offsets` | Beside component stages | The offsets of the stages take their place (page 53, and J.2, page 130) |
| `quantization` | A component of the codestream without quantisation, beside component stages | The products are not integers. The transform is irreversible |
| `decomposition` | First splits of another number than the levels, or `None` among them; more depths than levels, or a depth other than 1 to 3; more than 255 splits in `structure`, or a number that does not end with a level | F.2.5, pages 78 to 82 |
| `decomposition` | Derived steps, precincts and code-blocks as [above](#decompositions) | |
| `decomposition` | More than 15 lists of first splits, or 127 of sub-levels | Their indices end there |
| `kernel` | One that is reversible with quantisation, or irreversible without | Page 39 |
| `kernel` | Infinite or not a number, or a `K` of zero | The decoder divides by it |
| `kernel` | A low-pass gain other than G.2.1 asks for | [Kernels](#kernels) |
| `kernel` | More than 64 steps and coefficients together, or 254 kernels in an image | [Bounds](#bounds) |
| `kernel` | An irreversible one with numbers far beyond the samples | [Errors of a kernel](#errors-of-a-kernel) |
| `bypass_start` | Where no component of the codestream has code-blocks with a bypass | It would have no effect |
| `region`, `deadzone`, `trellis`, `decomposition`, `kernel` | On a component that the codestream, with fewer than the image, does not have | It would have no effect |
| `bits_per_sample` | A component of the codestream of more than 27 bits | [Depths](#depths) |
| `dc_offsets` | A count other than that of the components, or more than one DCO marker segment holds | |
| `dc_offsets` | Infinite, not a number, not whole without quantisation, or too far from the samples | [DC offsets](#dc-offsets) |
| `deadzone` | Any without quantisation, `Expounded` beside derived steps or of a wrong length | [Deadzones](#deadzones) |
| `trellis` | Any without quantisation | D.1, page 57 |
| `trellis` | Beside a deadzone adjustment other than zero | Table A.12 (page 32) has no style for both |
| `point_transform` | A gamma curve of a signed component | The text does not settle its [scale](part2-point-transforms.md#readings-of-the-text) |
| `point_transform` | A gamma curve with `E`, `S` or `A` of zero or a parameter over 24 bits | They divide, or do not fit |
| `point_transform` | A curve that falls | [The forward direction](#the-forward-direction) |
| `point_transform` | A table that does not end above where it starts, with more values than there are coded ones, or with a value over its precision | Pages 48 and 149 |
| `point_transform`, `bits_per_sample` | Depths outside the table above | |

DC offsets, a trellis and a bypass start go with every kind of layer. A constant changes no
error, and the encoder counts errors in the coefficients of the shifted samples.
Other than a trellis with a deadzone in one component, and DC offsets with
component stages, all eight extensions go with one another and with everything
else that the encoder writes: any tile grid, sampling, progression, tile-parts,
either kind of code-block or both, layers by coding passes, regions of interest,
and optional markers. A region is carried through the kernel and decomposition of
its component, so that every coefficient that reaches one of its samples is in it.

## Readings of the text

The encoder follows the readings that the decoder's documents record: for
[NLT](part2-point-transforms.md#readings-of-the-text), for [component
stages](part2-component-transforms.md#readings-of-the-text), for [DCO and the
deadzone](part2-offsets-and-deadzones.md#readings-of-the-text), for [the
trellis](part2-trellis-quantisation.md#readings-of-the-text), for
[decompositions](part2-arbitrary-decomposition.md#readings-of-the-text), for
[kernels](part2-symmetric-kernels.md#readings-of-the-text), for [the bypass
start](part2-block-coder.md#readings-of-the-text) and for [the marker
segments](part2-signalling.md#readings-of-the-text). These concern an
encoder alone.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Direction of a point transform (Annex K) | Defines what the decoder does | The parameters are the decoder's, and the encoder inverts the integers that it returns | Any forward rule is the encoder's own choice. This one is exact where an exact one exists |
| `R` in the step size (Part 1 Equation E-3, page 129) | The nominal dynamic range follows the bit depth of the component | The coded depth of SIZ | What is quantised are samples of that depth |
| Depth of a codestream component under stages (page 130) | None for the encoder. A decoder's intermediate components have none either | Signed, and the least that holds every value, or all but [the highest](#depths) | The products of an image are seldom unsigned, and a wider range costs a coarser scale for steps. A decoder clips nothing before the image |
| How a component collection is written over segments (pages 43 to 45, and J.2.1, page 131) | The bytes of a series are joined | A segment may end within a collection | The decoder reads it so. Another reading would start each segment with a collection, which a long one cannot do |
| Which indices a trellis takes (D.3, pages 59 and 60) | An informative method: the least sum of errors, by the squared difference or another measure | The squared difference to the value of the index, without the decoder's offset for small indices | The offset is the decoder's choice. Another measure could weigh bits as well |
| Ends of the bit-planes under a trellis | None | The largest index there is, where the Part 1 quantiser would fit | The error stays bounded, and what overflows does not depend on the trellis |
| Where sub-levels are named (Tables A.7 and A.9, pages 28 to 30) | COD and COC of the main header hold the index of a DFS, and those of a tile that of an ADS | The main header says all but the sub-levels, and each tile has a COC for them | The tables give no other place. A decoder that reads the main header alone finds another number of sub-bands than QCD or QCC has steps |
| Coding a component without sub-levels where the lists ask for none | None | As without the lists | Rule 1 |
| Type of the numbers of a kernel (Table A.28, page 40) | Any of five | The shortest that holds them all, and no 128-bit one | The decoder's kernel is then the caller's to the last bit |
| Guard bits with a kernel | None | More of them, by the most that a coefficient can be | The bit-planes that Part 1 suggests are for its own filters |
| Guard bits with an offset | None | More of them, by the reach of the shifted samples | The bit-planes that Part 1 suggests hold samples centred on zero |

## Bounds

The NLT marker segments of an image take at most 16 MiB together. A table that
all components share counts once. The other counts follow from the length fields
and the number of components.

An encode holds the marker segments of the main header, less the comments, until
it ends. They count against `max_working_bytes`, beside what
`general_encode_requirements` tells. So a caller with large tables of point
transforms or large arrays of component stages allows for them too, about as many
bytes as they take in the codestream.

Components of up to 16 decoded bits go through a table of every sample's coded
value where a tile has at least as many samples of the component. It takes four
bytes for each entry, at most 256 KiB for each thread that codes tiles, and is
part of the working bytes that `general_encode_requirements` tells. Other
samples are searched one by one: two searches over the coded values, of at most
27 steps each. The stop flag is read every 4,096 samples that are searched. DC
offsets and deadzones take no storage.

Component stages take at most 255 stages, 255 arrays and 255 sets of offsets
that differ, 16,383 collections in a stage, which is as far as Qmcc counts
(Table A.34, page 44), 16,384 components, and 2^21 elements and indices
together. Components that a stage only hands on can share a collection.
Multiplying the stages and inverting the matrix may take 2^30 multiplications
each, which is that of 1,024 components that all depend on one another. The
limits are checked before the work is done, and the stop flag is read for each
row. The arithmetic for a sample is one multiplication for each weight of `B`
that is not zero.

A tile needs the planes of every image component that a later codestream
component is still made of, so where every component depends on all others it
holds all planes of the tile at once, four bytes for a sample, beside what a
single component takes. The matrices and planes are part of the working bytes
that `general_encode_requirements` tells. The marker segments count beside it, as
above: 2, 4 or 8 bytes for each element, by its type, of the arrays that differ,
and 1 or 2 for each index. Each tile's component stages run on the thread
that codes the tile. After those stages the encoder can
[share standard wavelet levels and code-blocks](general-encode.md#threading).
Special decompositions and kernels stay on the tile's thread.
Deriving arrays shares the samples among threads.
It takes a multiplication for each pair of components at each position.

A decomposition has at most 32 levels and 255 further splits, and a kernel at most 64
steps and coefficients together, the most that the decoder admits, since each one
costs time for each sample. What components ask is compared before anything is
worked out, and 254 different requests are the most. For each the encoder keeps its
list of sub-bands and 6 KiB for its kernel, with its weights, and while it works those
out up to 125 KB more. The planes are transformed in place, 16 lines at a time, with one
line of 16 samples side by side for each thread. All of it is part of the working
bytes. The stop flag is read for each 16 lines and for each halving of the weights.

A trellis takes 5 bytes for each coefficient of one code-block, and 8 more where
layers have targets, so at most 52 KiB for each thread. That is within what the
encoder already counts for the state of the block coder. Its work is the same for
every coefficient. The stop flag is read between code-blocks, of at most 4,096
coefficients each.

A bypass start takes no storage. The code-block styles bound the segments of a
code-block as in Part 1, and the encoder has always counted storage for one segment for
each coding pass.

The storage of all the extensions, for the slope of [the bypass start](#bypass-start)
with one tile, is little beside that of the samples and coefficients. Without
quantisation the encoder counts 16.9 MB, and 17.2 MB with a kernel or a decomposition.
With quantisation it counts 50.5 MB, and 50.8 MB with these. The other extensions add
less than 0.1 MB there, and all of them together 0.3 MB.

In a release build on one thread, on an image of 4 million equal samples that
took 14 to 22 ns a sample without an extension:

| Extension | Added for each sample |
|---|---|
| DC offset, deadzone or sign-magnitude | Up to 4 ns |
| Table of 256 values, 16-bit samples | 3 to 5 ns |
| Gamma curve, 16-bit samples | About 20 ns, nearly all for the table of 65,536 samples |
| Table of 256 values, 17-bit samples, searched one by one | About 230 ns |
| Gamma curve, 17-bit samples, searched one by one | About 570 ns |

For a trellis the image was a noisy slope of the same size, since the time depends
on what is coded. With three steps, either kind of code-block, and one layer or a
target, it added 23 to 94 ns for each sample to the 21 to 39 ns without one, on a
busy machine. The most was with the finest step and classic code-blocks, whose
file grew to three times the size.

Component stages were timed on images of 12 million equal samples in all,
without an extension 19 to 20 ns a sample, with one array in which every element
counts:

| Components | Added for each sample | Deriving such an array |
|---|---|---|
| 3 | 2 ns | 8 ns |
| 16 | 8 ns | 9 ns |
| 64 | 21 ns | 18 ns |

Decompositions and kernels were timed on the image of equal samples with five levels.
Without them it took 21 ns a sample with 5-3 and 28 ns with 9-7. These
are whole times and not additions, since the transform stands in the place of that one:

| Extension | 5-3 or a reversible kernel | 9-7 or an irreversible kernel |
|---|---|---|
| Levels that split one way, or one way and both in turn | 13 ns | 16 to 17 ns |
| Kernels of two steps, or of four with two of them on more neighbours | 14 to 18 ns | 23 to 41 ns |
| Three splits in each level | 23 ns | 27 ns |

The kernels at 39 and 41 ns do not make zeros of equal samples, so that classic
code-blocks have more to code. On the noisy slope none took longer than Part 1's own
by more than 4 ns. A stage, a table, splits of both kinds, a kernel and a trellis
together took 85 ns a sample there, against 92 ns without an extension and with the same
steps, and 69 ns with a start at the second bit-plane too. The bits that are left to code
decide it more than the extensions do.

Without Part 2 parameters, an encoder with this code and one without it ran the
same number of instructions to within 0.002% on four images of 18 million
samples, and asked for the same storage. With layers of a target size, the
trellis code changed the number by -4.2% to +0.9% on the four, and the time by
no more than runs differ. The code of the component stages changed it by at most
0.003%, and that of decompositions and kernels by at most
0.007%. They wrote the same
codestreams, or refused with the same errors, for 600,000 random images and options,
when the trellis was added, when the component stages were, when decompositions
and kernels were, and when the bypass start was. That one changed the number of
instructions by -0.5% to 0.0%.

## Evidence

- **Against the text.** `Rsiz` and each byte of DCO, NLT, QCD and QCC are
  compared with bytes worked by hand from the tables, for every type and style,
  with one component and several. Quantiser indices, forward transforms, their
  ties and their ends, and offsets are worked by hand from the equations with
  parameters of our own. So are the indices of a trellis for a few coefficients.
- **Component stages.** CBD, MCT, MCC, MCO, SIZ and SGcod are compared with bytes
  worked by hand from the tables, in each form, for one stage and several, and for
  series over several segments. The samples of the codestream, their depths and
  least-squares inverses are worked by hand from Equation J-2 with arrays of our
  own. Dense arrays of 41 and 43 components are multiplied out against the forward
  samples. Arrays from an image are compared with eigenvectors worked by hand, and
  for many components with the covariances that they must give back.
- **The trellis.** For short runs of coefficients every sequence of indices is
  tried through the decoder's reconstruction, and none has less error than the one
  taken. For whole code-blocks the indices equal those of a second search, written
  apart from this one for the decoder's tests. With layers, the error foretold for
  each prefix equals that of the decoded samples to nine digits, for each block
  coder, with a region of interest and without, on images without a wavelet, where
  a coefficient is a sample.
- **Decompositions and kernels.** DFS, ADS, ATK and the fields of COD, COC, QCD and QCC
  that go with them are compared with bytes worked by hand from the tables, for each
  type of number, and the order, gains and halvings of the sub-bands with a list worked
  by hand from Annex F. Forward samples of short lines are worked by hand from the
  equations of Annex G. The weights and the most that a coefficient can be are compared
  with whole lines that the tests transform one unit at a time, and for the filters of
  Part 1 with the weights in use there. Samples of 1 to 27 bits at both ends of their
  range, in structures and kernels drawn at random, come back exactly without
  quantisation, and otherwise within what the synthesis filters make of the steps,
  which the tests compute apart from the encoder. The parameters are our own.
  Irreversible kernels with factors from 1e-308 to 1e308, on flat images too, are
  refused or give codestreams that decode.
- **The bypass start.** `Rsiz`, CAP and COD are compared with bytes worked by hand from
  the tables for each start, with precincts, HT code-blocks in another component,
  offsets and stages. The bits of raw passes of a small code-block are worked by hand.
  Every start comes back exactly with every combination of the other styles, from 1 bit
  to 27, in one layer and in many. Targets of size and quality are met with each.
- **Errors at the extremes.** Codestreams are decoded and every sample is held
  to the errors above, computed from the synthesis filters and from curves that
  the tests write anew in floating point. The images are noise, both ends of the
  range in turn, and a slope; the depths 1 to 27 bits of either sign, and to 32
  decoded bits; the adjustments include both ends of their range, and the
  offsets fractions and values far outside the samples. A trellis is held to 17/16
  of a step, with derived and expounded steps. Components of every depth from 1
  to 27 bits and either sign, at both ends of the range, go through component
  stages, and each sample is held to the errors of the codestream's components
  as the arrays weigh them, computed from the synthesis filters; with fine steps
  each comes back exactly.
- **Together.** Images whose components draw their extensions, block coders, styles
  and levels at random come back within what the steps, the synthesis filters, the
  stages and the curves allow, or exactly without quantisation. Every pair of the
  extensions and of the component transforms that the encoder admits comes up, under
  tile grids, progressions, tile-parts, regions, layers of each kind and optional
  markers.
- **Resources.** The allocation test meters encodes with point transforms,
  component stages, trellises, decompositions, kernels and bypass starts against the
  working bytes that they count. Any number of threads gives the same bytes. Limits and
  the stop flag are tested through the facade. A fuzz target writes with all eight
  extensions, reads what it wrote, and then damages it: a byte changed, the end cut off,
  or bytes copied over others must give a decoded image or an error.

This decoder and encoder share the function that evaluates a curve, so a round
trip cannot show a misreading of it. The hand-worked values do that, and the
tests' own curves. The trellis encoder likewise shares two functions with the
decoder, for the offset of a small index and for the approximate reconstruction,
and the readings that it follows. The transform of any kernel is the encoder's own,
with no function of the decoder's. The factors of 9-7 for a component that has a
decomposition alone are the ones that both use for Part 1.

The [repeatable Part 2 comparison](part2-qualification.md) checks a separate
set of cases in both directions where a writer is available. The following
earlier survey alone gives no interoperability guarantee.

OpenJPEG 2.5, OpenJPH 0.32 and FFmpeg 9 were
run on 28 small codestreams that use one extension each. OpenJPH refused gamma
curves, tables and extended quantisation styles. OpenJPEG refused DC offsets,
gamma curves and tables. FFmpeg refused extended quantisation styles. A reader
that does not refuse may still ignore an extension and return other samples:
OpenJPEG did so for a deadzone and OpenJPH for a DC offset, without a warning,
and FFmpeg for DC offsets and point transforms, with one.

Of a sign-magnitude conversion OpenJPH 0.32 made what we do. It read signed HT
codestreams of 8 to 20 bits exactly with the 5-3 transform and within one level
with 9-7, but for samples at the ends of the range at 8 bits, which wrapped to the
other end. OpenJPEG read such codestreams with wrong samples.

On three small codestreams with one component stage, OpenJPEG refused the
component transform that COD names. FFmpeg warned of each marker segment and
OpenJPH of `Rsiz`, and both returned the codestream's components as if they were
the image's.

On eight small codestreams with a trellis, OpenJPH refused the styles. OpenJPEG
read all four classic ones to other samples without a warning: near the image
with expounded steps, and far from it with derived ones. FFmpeg warned of the
style, refused derived steps, and returned a flat image for expounded ones.

On 20 small codestreams with decompositions or kernels, OpenJPEG refused all and
FFmpeg the decompositions. FFmpeg warned of the ATK marker segment and returned other
samples for the kernels. OpenJPH refused all as they stand, but other forms of the same
images show how it reads two of the marker segments:

- It takes DFS from a component that a COC names, with an index of 16 bits, as Table
  A.25 has it. With the extra index byte and adjusted length, levels that split
  one way came back exactly without quantisation, and within the steps with it.
  This observation concerns interoperability with that reader. Our
  [encoder](#signalling) still writes 8 bits.
- It takes kernels with one coefficient in each step and an even first step, and starts
  with the first step in ATK, where the text starts with the last (G.2.2.2, page 98).
  With the steps in the opposite order, and nothing else changed, four such kernels
  came back exactly or within the steps. As we write them it returned other samples
  without a warning.

Of 24 small codestreams with raw passes, 18 had a bypass start. OpenJPEG refused the
header of those and FFmpeg returned no image for them. Both read the other six. OpenJPH
reads no classic code-blocks.

## References

ISO/IEC 15444-2:2023, retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`:
Annex A (PDF pages 27–52), Annex B (pages 53–54), Annex C (pages 55–56), Annex D
(pages 57–63), Annex F (pages 72–95), Annex G (pages 96–102), Annex J (pages 130–138),
Annex K (pages 146–150) and Annex P (pages 402–403). ISO/IEC 15444-1:2024, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`: E.1 and G.1.
