# Colour code points

A JPX or JPH file can give its colour by four code points of Rec. ITU-T H.273 |
ISO/IEC 23091-2 in place of an enumerated colourspace or an ICC profile. This is
the parameterised method, 5, of its `colr` box. This page lists what each value
does here, and the readings of the text.

| File | Text | Rendered by |
|---|---|---|
| JPX | ISO/IEC 15444-2:2021 M.11.7.3.4, pages 198 and 199 | `decode_jpx_layer`, `compose_jpx` and `compose_jpx_thread` |
| JPH | ISO/IEC 15444-15:2019 D.4.3, page 63 | `decode`, `decode_into`, `decode_rendered_partial` and the other requests for a rendered image |

`inspect_color_code_points` gives the code points of a JPH file as they are
stored, and `JpxColorMethod::Parameterized` those of a JPX file.
`FileColor::CodePoints` [writes them](file-writing.md#colour) to a JPH file.

Clauses, tables and operations are those of ISO/IEC 23091-2:2025, the third
edition, whose text is that of Rec. ITU-T H.273 (07/2024). Pages of other texts
are PDF pages.

## Code points

A value that is not in these tables, or that they call reserved, is refused by
its name and number. So is every value over 255. The tables end at 255, and the
refusal calls those reserved too.

### ColourPrimaries

Clause 8.1, Table 3. Each gives the chromaticities of red, green, blue and white.

| Value | What it stands for | Here |
|---|---|---|
| 1 | BT.709 and sRGB | Rendered |
| 2 | Unspecified | Refused: the file does not state its colour |
| 4 | BT.470 System M, with the white of illuminant C | Rendered |
| 5 | BT.601 with 625 lines | Rendered |
| 6, 7 | BT.601 with 525 lines, and SMPTE ST 240 | Rendered, alike |
| 8 | Colour film, with the white of illuminant C | Rendered |
| 9 | BT.2020 and BT.2100 | Rendered |
| 10 | X, Y and Z of SMPTE ST 428-1 | Rendered |
| 11 | SMPTE RP 431-2, with the white of digital cinema | Rendered |
| 12 | SMPTE EG 432-1, the same with the white D65 | Rendered |
| 22 | A set for which the text names no other specification | Rendered |
| 0, 3, 13 to 21, 23 to 255 | Reserved | Refused |

### TransferCharacteristics

Clause 8.2, Table 4. Each relates linear light to a signal.

| Value | What it stands for | Here |
|---|---|---|
| 1, 6, 14, 15 | BT.709, BT.601, and BT.2020 at 10 and at 12 bits: one function | Rendered, alike |
| 2 | Unspecified | Refused: the file does not state its colour |
| 4 | Display gamma of 2.2 | Rendered |
| 5 | Display gamma of 2.8 | Rendered |
| 7 | SMPTE ST 240 | Rendered |
| 8 | Linear | Rendered |
| 9, 10 | Logarithmic, over 2 and over 2.5 decades | Rendered. The signal 0, which every light below the range has, is black |
| 11 | xvYCC: the function of 1, with negative light | Rendered |
| 12 | BT.1361: the function of 1, with light from -0.25 to 1.33 | Rendered |
| 13 | sRGB with matrix 0, and otherwise sYCC, which has negative light too | Rendered |
| 16 | PQ | Refused: see [below](#high-dynamic-range) |
| 17 | SMPTE ST 428-1 | Rendered |
| 18 | HLG | Refused: see [below](#high-dynamic-range) |
| 0, 3, 19 to 255 | Reserved | Refused |

### MatrixCoefficients

Clause 8.3, Table 5 and operations 11 to 87. Each says what the three colour
channels hold.

| Value | What it stands for | Here |
|---|---|---|
| 0 | Red, green and blue, or X, Y and Z | Rendered |
| 1 | Luma and two differences of BT.709 | Rendered |
| 2 | Unspecified | Refused: the file does not state its colour |
| 4 | The same of the FCC rules of 1953 | Rendered |
| 5, 6 | The same of BT.601, which sYCC has | Rendered, alike |
| 7 | The same of SMPTE ST 240 | Rendered |
| 8 | YCgCo, or YCgCo-R where the differences have one bit more than luma | Rendered |
| 9 | Luma and two differences of BT.2020 | Rendered |
| 10 | BT.2020 with constant luminance | Rendered |
| 11 | Y'D'ZD'X of SMPTE ST 2085 | Refused: the printed operation for D'X does not use X, so it cannot be undone |
| 12 | Luma and two differences, by constants that follow from the primaries | Rendered |
| 13 | The same with constant luminance | Rendered |
| 14 | ICtCp | Rendered with a transfer that is. The refused PQ and HLG are what BT.2100 uses it with |
| 15 | IPT-C2 | Refused: the text has operations for its signals, and none that make samples of them |
| 16, 17 | YCgCo-Re and YCgCo-Ro, whose luma has 2 bits and 1 bit more than red, green and blue | Rendered |
| 3, 18 to 255 | Reserved | Refused |

### VideoFullRangeFlag

Clause 8.3, operations 21 to 38.

| Value | Samples | Here |
|---|---|---|
| 0 | The narrow range: 16 to 235 at 8 bits, and 16 to 240 for differences | Rendered from 8 bits up. The text has nothing for fewer, which are refused |
| 1 | The full range of the bit depth | Rendered |

## From samples to sRGB

The conversion goes back through the text, in numbers of 64 bits:

1. The samples become signals by the range flag and their own bit depths. Black
   is 0 and white 1, and a difference is from -0.5 to 0.5.
2. The matrix gives the signals of red, green and blue. With constant luminance
   (10 and 13) the light of each comes first, and green is what is left of the
   luminance. ICtCp gives the signals of cone responses, whose light has a
   matrix of its own to red, green and blue. YCgCo is undone in integers.
3. The transfer function is inverted, from signals to linear light.
4. The primaries and white give X, Y and Z. The white is adapted to that of sRGB
   by the linear Bradford transformation, as [ICC
   profiles](jp2-presentation.md#any-icc-profile) have it (ICC.1:2010 Annex E.3,
   pages 118 and 119). Then come the primaries of sRGB.
5. The light is clipped to 0 and 1 and encoded as Equation J-8 of ISO/IEC
   15444-1 has it, which ICC colour uses too.

With ColourPrimaries 1 and TransferCharacteristics 13 the signals of red, green
and blue already are those of sRGB, so steps 3 to 5 leave out everything but the
clipping. With matrix 0 and the full range too, samples stay as they are.

The output is `Rgb`, or `Rgba` with a straight opacity. The colours take the
finest precision among the three, rounded to nearest. Opacity is as it was.

## What is refused

Every refusal is `J2kError::Unsupported` with `UnsupportedFeature::ColorModel`
where the colour is the reason. It names the value or the rule. The caller can
always take the samples, which are not converted, with `DecodeMode::Components`
or `read_jpx_codestream`, and apply the code points by other means.

### High dynamic range

PQ and HLG are defined, and are refused all the same. PQ states light up to
10 000 candelas per square metre, and HLG that of a scene whose white depends on
the display. A picture for sRGB needs a white level and a way to compress what is
brighter. ISO/IEC 23091-2 gives neither, and nor does another text at hand.
Rec. ITU-R BT.2100, BT.2390 and BT.2408, which are about such conversions, are
not at hand.

### Samples

- Red, green and blue in the narrow range (matrix 0) have one bit depth. The
  channels of a file that has several are refused.
- YCgCo needs integers of a known depth, and both differences alike. For 8 they
  have the depth of luma or one bit more.
- Fixed-point and floating-point channels of a JPX layer are rendered as red,
  green and blue, or luma, of the full range, where the greatest value is 1. The
  text has no operations for them as differences or in the narrow range.
- Premultiplied opacity would have to be undone before the conversion. As for
  sYCC, it is refused.
- Subsampled channels of a JPH file are held on the image grid for every matrix
  but 0, [as for sYCC](jp2-presentation.md#subsampled-sycc). The code points do
  not state where the chroma samples are. A JPX layer places its components by
  its registration, as [for any other colour](jpx.md#rendering-one-layer).

## Readings

| Text | Doubt | Reading |
|---|---|---|
| The edition. ISO/IEC 15444-2:2021 cites ISO/IEC 23091-2 without a date, and ISO/IEC 15444-15:2019 cites Rec. ITU-T H.273 (12/2016), whose twin was then ISO/IEC 23001-8 | The two differ | That of 2025 for both. A value that both have means the same but for 13, below. Matrices 15 to 17 came after 2016, so a JPH file that keeps to its own reference has none |
| Clause 8.2, value 13, and clause 8.3, value 1 | Earlier editions put sYCC with matrix 1, and gave 13 one function | The current ones: sYCC is matrix 5, and 13 has negative light unless the matrix is 0. A signal below 0 or above 1 is where the two would differ |
| Clause 8.2, values that describe a camera, not a display | A standard display for some of them, BT.1886, has another function. It is not at hand, and the text does not require it | The inverse of the function that the text gives |
| Clause 8.2, values 1, 6, 7, 11 to 15 | The constants alpha and beta are given in decimals, and as the numbers for which the two pieces of the curve join smoothly | Those numbers |
| Clause 8.2, value 17 | A light of 1 is 48 candelas per square metre and a signal of 1 is 52.37, so the highest signals are brighter than white | They are clipped with all other light above 1 |
| Clause 8.1, value 10 | Its primaries are X, Y and Z, with a white of equal energy | That white is adapted, as any other |
| Clause 8.3, matrix 0 | In video, the first channel is green, then blue, then red | Colour 1 is red or X, colour 2 green or Y and colour 3 blue or Z, by the order of the colours of ISO/IEC 15444-1 I.5.3.6 (pages 176 to 178) and of ISO/IEC 15444-2 M.11.7.5 |
| Clause 8.3, operations 51 to 53 | A note says that a difference of YCgCo can be one more than its bit depth holds | A file cannot hold that value, and nothing is done about it. The way back is by the operations that the text gives |
| Clause 8.3, operations 62 to 65 | Red is taken from blue, which can be out of range | From the blue that is clipped, as the operations have it |
| Clause 8.3, the other matrices | The channels of a JPEG 2000 file are not named after them | Colour 1 is luma or its like, colour 2 the difference of blue (Cb, Cg, Ct) and colour 3 that of red (Cr, Co, Cp) |
| Clause 8.3, matrix 8 | Bit depths of luma and differences choose between YCgCo and YCgCo-R | The depths of the channels |
| Clause 8.3, full range | The integers are of one depth, and files can have another for each channel | Each channel by its own depth |
| ISO/IEC 15444-2 M.11.7.2, page 193 | A signed sample of 0 has no light or no colour | A signed difference in a JPX layer is about 0. A JPH file has unsigned colours only, as a JP2 file |
| The seven bits after the range flag | They are reserved | They are ignored |

## Evidence

No published test files or values are at hand for these conversions. They are
implemented from the text, checked by the project's own tests and compared with
one other program. The tests in `crates/emuella-j2k-core/src/h273/tests.rs`,
`crates/emuella-j2k-core/src/jpx/layer/tests.rs` and
`crates/emuella-j2k-test-support/tests/general_presentation.rs` have:

- Results worked by hand from the operations, in decimal arithmetic of 40 digits
  outside the project's code.
- A second calculation, which goes forwards: from chosen light through
  primaries, transfer, matrix and range to samples, by the operations as the
  text has them. Every combination of the values that are rendered comes back to
  the sRGB of the light, in both ranges and at several depths.
- Every value from 0 to 255 of each code point, and some above, rendered or
  refused by its name as the tables above say.
- Code points of sRGB against the enumerated colourspace, for every number
  format of a JPX layer.
- JPH files rendered whole and in parts, with palettes, channel definitions and
  subsampled chroma, and boxes that are too short or too long.

### As converted by FFmpeg

FFmpeg 9.0.2 has two converters that take code points, the `zscale` and
`colorspace` filters. They were run as programs on the same samples as JPH files
of these code points, and nothing of theirs is in the repository. The samples were
the 17 by 17 by 17 or 16 by 16 by 16 colours of an even grid of red, green and
blue, at 12 bits. Differences are in steps of 4095.

| Code points | Greatest difference |
|---|---|
| `zscale`: primaries 1, 4 to 9, 11, 12 and 22 with transfer 13, over matrices 1 and 4 to 9 in both ranges | 3 |
| `zscale`: primaries 10 with transfer 13 and matrix 0, and primaries 4 with transfer 4 | 4 |
| `zscale`: transfers 5 and 8 | 2 |
| `zscale`: matrix 10 with transfers 14 and 15, and 12 and 13 with primaries 9 and 12 | 1 |
| `colorspace`: transfers 1, 4, 5, 6, 7, 13 and 14, and primaries 1, 4 to 9, 11, 12 and 22, for colours that sRGB has. Its output was luma and chroma, turned to red, green and blue apart from it | 8 |

They differ from this project, and in part from each other, in these:

- `zscale` takes transfers 1, 6, 7, 11 and 14 to linear light by another function,
  which makes a difference of up to 35 % of the range. It uses the inverse of the
  text's function with matrices 10 and 13, where it agrees. `colorspace` always
  uses the inverse and agrees throughout. This is the reading on cameras and displays
  above.
- For transfers 9 and 10, `zscale` gives the signal 0 the least light that has a
  signal, and not black. Every other signal agrees.
- With constant luminance from the primaries (matrix 13) and transfer 13,
  `zscale` gives what this project gives for transfer 14. The text has the
  function of the transfer in question there.
- `colorspace` differs with YCgCo (matrix 8) by up to 60 steps in the narrow
  range of primaries 1, and by up to 2 625 with every other set of primaries in
  both ranges. The cause is not known. `zscale` agrees with this project there
  within 3.
- `zscale` did not take the narrow range of matrix 0, nor matrix 14.
- `zscale` has no transfers 12 and 17, and neither has matrices 16 and 17. These,
  matrix 14 and the narrow range of matrix 0 are checked by the project's tests
  only.
