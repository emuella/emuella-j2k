# Part 2 encoding

Status: the [general encoder](general-encode.md) writes the non-linear point
transforms, the variable DC offsets and the variable deadzones of ISO/IEC
15444-2:2021, as raw J2K and HTJ2K codestreams. They are implemented from the
text and self-checked. The other extensions of [the model](#the-model) are
planned and not written yet.

An image encoded without them is as before: the codestream is one of Part 1 or
Part 15, byte for byte what the encoder wrote before it knew Part 2.

Clauses and pages are those of ISO/IEC 15444-2:2021, PDF pages, retrieval
revision `cfb91bb6371f797e23b4a589faa555746fef4be6`, unless Part 1 is named. The
code is `general_encode/part2.rs` in `emuella-j2k-codestream`.

## The model

The caller describes the *inverse* of what the encoder does, because that is
what a codestream holds: the curve that the decoder applies, the offset that it
adds, the arrays and kernels that it uses. The encoder derives its forward step
from those and never writes a parameter that the caller did not give. It has no
defaults and no presets.

`GeneralEncodeMarkers::part2` is a `GeneralEncodePart2`. It is empty by default.
One field holds what is said once for all components, such as DC offsets, and
`components` has one `GeneralEncodePart2Component` for each component, or none.
Everything is borrowed from the caller. Every type is `#[non_exhaustive]` and
built from a constructor or `Default` and `with_` methods, so a later extension
is a new field.

An encoder runs these steps. A step without an extension is that of Part 1.

| Step | Extension of Part 2 | Text | State |
|---|---|---|---|
| 1. Samples to coded samples | Non-linear point transform | Annex K | Written |
| 2. Between components | Irreversible array decorrelation, in stages, with offsets | Annex J | Planned |
| 3. Level shift, without step 2 | Variable DC offset | Annex B | Written |
| 4. Wavelet transform | Whole-sample symmetric kernels; arbitrary decomposition | Annexes G and F | Planned |
| 5. Quantisation | Variable deadzone | Annex C | Written |
| 5. Quantisation | Trellis coded quantisation | Annex D | Planned |
| 6. Code-blocks | Start of the arithmetic coding bypass | Annex P | Planned |

The steps are apart, and each extension replaces one. What crosses from one to
the next is a plane with a depth and a sign:

- The **decoded** depth is that of the caller's samples, and of what a decoder
  returns.
- The **coded** depth is what SIZ declares. A point transform sets it. The
  component transform, step sizes, guard bits and weights for rate control go by
  the coded depth and never by the decoded one.

Four rules hold for every extension, written or planned.

1. **Signalling follows use.** `Rsiz` has bit 15 and the bit of an extension
   only when the codestream uses it, and no Part 2 marker segment is written
   without need. Parameters that change nothing, such as a deadzone adjustment
   of zero, count as no use.
2. **A combination without a rule is refused** by the name of its parameter,
   before any sample is read. That holds for what the text excludes, for what it
   leaves open, and for what this decoder does not read.
3. **Rate control counts errors in the image.** A target of size or quality is
   refused where the encoder cannot weigh an extension's error in the samples
   that a decoder returns.
4. **What the caller supplies is bounded.** The count of parameters and the work
   for each sample are limited, the storage is part of what
   `general_encode_requirements` tells, and every loop over samples reads the
   stop flag.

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
both sides.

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

## Signalling

| Field | Value |
|---|---|
| `Rsiz` (Table A.2, page 27) | Bit 15, with bit 0 for DC offsets, bit 1 for deadzones and bit 9 for point transforms. With HT code-blocks also bit 14, which goes with CAP |
| CAP | As for Part 15 without extensions. Its Part 2 bits are for extensions that `Rsiz` has no bit for, and none here is |
| SIZ depths | The coded ones |
| DCO (pages 34 and 35) | One, in the main header, for all components |
| NLT (pages 46 to 48) | In the main header: one for all components where they share transform, depth and sign, and otherwise one for each that has a transform. It has the decoded depth and sign |
| QCD and QCC (page 32) | An extended style where the component has an adjustment other than zero, and a Part 1 style where it has none |

DCO and then NLT stand in the main header between the marker segments of
quantisation and regions and those of progression, comments and pointers. Tiles
have no parameters of their own.

## Refused by name

| Parameter | Refused | Reason |
|---|---|---|
| `part2` | A count of `components` other than zero or that of the image | |
| `part2` | Any extension under a digital cinema profile | A profile of Part 1 has its own `Rsiz` |
| `part2` | Any extension in `encode_general_file` or `Mj2Writer::encode_frame` | A JP2, JPH or Motion JPEG 2000 file holds a codestream of Part 1 or Part 15. `wrap_codestream` and `write_frame` refuse a finished one as `Unsupported` |
| `quality_layers` | Layers of a target size or quality beside a point transform or a deadzone | Rule 3: the weights do not include the slope of a curve or the wider zero bin. Layers by coding passes, and one layer with everything, are admitted |
| `dc_offsets` | A count other than that of the components, or more than one DCO marker segment holds | |
| `dc_offsets` | Infinite, not a number, not whole without quantisation, or too far from the samples | [DC offsets](#dc-offsets) |
| `deadzone` | Any without quantisation, `Expounded` beside derived steps or of a wrong length | [Deadzones](#deadzones) |
| `point_transform` | A gamma curve of a signed component | The text does not settle its [scale](part2-point-transforms.md#readings-of-the-text) |
| `point_transform` | A gamma curve with `E`, `S` or `A` of zero or a parameter over 24 bits | They divide, or do not fit |
| `point_transform` | A curve that falls | [The forward direction](#the-forward-direction) |
| `point_transform` | A table that does not end above where it starts, with more values than there are coded ones, or with a value over its precision | Pages 48 and 149 |
| `point_transform`, `bits_per_sample` | Depths outside the table above | |

DC offsets alone go with every kind of layer. A constant changes no error, and
the encoder counts errors in the coefficients of the shifted samples. All three
extensions go with one another and with everything else that the encoder writes:
any tile grid, sampling, progression, tile-parts, either kind of code-block or
both, layers by coding passes, regions of interest, and optional markers.

## Readings of the text

The encoder follows the readings that the decoder's documents record: for
[NLT](part2-point-transforms.md#readings-of-the-text), for [DCO and the
deadzone](part2-offsets-and-deadzones.md#readings-of-the-text) and for [the
marker segments](part2-signalling.md#readings-of-the-text). These concern an
encoder alone.

| Subject | Text | Reading in use | Reason, and the other reading |
|---|---|---|---|
| Direction of a point transform (Annex K) | Defines what the decoder does | The parameters are the decoder's, and the encoder inverts the integers that it returns | Any forward rule is the encoder's own choice. This one is exact where an exact one exists |
| `R` in the step size (Part 1 Equation E-3, page 129) | The nominal dynamic range follows the bit depth of the component | The coded depth of SIZ | What is quantised are samples of that depth |
| Guard bits with an offset | None | More of them, by the reach of the shifted samples | The bit-planes that Part 1 suggests hold samples centred on zero |

## Bounds

The NLT marker segments of an image take at most 16 MiB together. A table that
all components share counts once. The other counts follow from the length fields
and the number of components.

Components of up to 16 decoded bits go through a table of every sample's coded
value where a tile has at least as many samples of the component. It takes four
bytes for each entry, at most 256 KiB for each thread that codes tiles, and is
part of the working bytes that `general_encode_requirements` tells. Other
samples are searched one by one: two searches over the coded values, of at most
27 steps each. The stop flag is read every 4,096 samples that are searched. DC
offsets and deadzones take no storage.

In a release build on one thread, on an image of 4 million equal samples that
took 14 to 22 ns a sample without an extension:

| Extension | Added for each sample |
|---|---|
| DC offset, deadzone or sign-magnitude | Up to 4 ns |
| Table of 256 values, 16-bit samples | 3 to 5 ns |
| Gamma curve, 16-bit samples | About 20 ns, nearly all for the table of 65,536 samples |
| Table of 256 values, 17-bit samples, searched one by one | About 230 ns |
| Gamma curve, 17-bit samples, searched one by one | About 570 ns |

Without Part 2 parameters, an encoder with this code and one without it ran the
same number of instructions to within 0.002% on four images of 18 million
samples, and asked for the same storage. They wrote the same codestreams, or
refused with the same errors, for 600,000 random images and options.

## Evidence

- **Against the text.** `Rsiz` and each byte of DCO, NLT, QCD and QCC are
  compared with bytes worked by hand from the tables, for every type and style,
  with one component and several. Quantiser indices, forward transforms, their
  ties and their ends, and offsets are worked by hand from the equations with
  parameters of our own.
- **Errors at the extremes.** Codestreams are decoded and every sample is held
  to the errors above, computed from the synthesis filters and from curves that
  the tests write anew in floating point. The images are noise, both ends of the
  range in turn, and a slope; the depths 1 to 27 bits of either sign, and to 32
  decoded bits; the adjustments include both ends of their range, and the
  offsets fractions and values far outside the samples.
- **Together.** All three extensions pass, on components of unlike depth, sign
  and sampling, with every block coder, progression and tile-part division,
  tiles, layers by coding passes, regions, TLM, PLT and PPT.
- **Resources.** The allocation test meters encodes with point transforms
  against the working bytes that they count. Any number of threads gives the
  same bytes. Limits and the stop flag are tested through the facade.

This decoder and encoder share the function that evaluates a curve, so a round
trip cannot show a misreading of it. The hand-worked values do that, and the
tests' own curves.

**No interoperability is claimed.** OpenJPEG 2.5, OpenJPH 0.32 and FFmpeg 9 were
run on 28 small codestreams that use one extension each. OpenJPH refused gamma
curves, tables and extended quantisation styles. OpenJPEG refused DC offsets,
gamma curves and tables. FFmpeg refused extended quantisation styles. A reader
that does not refuse may still ignore an extension and return other samples:
OpenJPEG did so for a deadzone and OpenJPH for a DC offset, without a warning,
and FFmpeg for DC offsets and point transforms, with one.

## References

ISO/IEC 15444-2:2021, retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`: Annex A (PDF pages 27–52), Annex B
(pages 53–54), Annex C (pages 55–56) and Annex K (pages 146–150). ISO/IEC
15444-1:2024, retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`: E.1
and G.1.
