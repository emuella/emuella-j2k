# emuella-j2k-icc

This crate is an implementation dependency. For a supported Rust application
API in 0.1.x, use the [codec facade](https://github.com/emuella/emuella-j2k/blob/main/README.md#get-started).

This dependency-free Rust package reads ICC profiles of major versions 2 and 4
within stated bounds and converts device values of 1 to 15 channels, such as
RGB, grey, CMYK, L\*a\*b\* and named colours, through the profile connection
space (PCS) to sRGB, linear sRGB or D50 XYZ. It evaluates grey and
three-component matrix models and lookup tables, under each of the four
rendering intents. It is `no_std` with `alloc` and contains no unsafe code.

Its authority for version 4 is ICC.1:2010 (profile version 4.3), read from the
reviewed retrieval revision `f5cfea6325d627acd80467b4193ebdde46bf055c`. For
version 2 it is ICC.1:2001-04 (profile version 2.4), under
[Version 2](#version-2). The conversion from the PCS to sRGB is that of ISO/IEC
15444-1:2024 J.8.3 instead. The package is implemented from those texts and
self-checked: its tests use hand-built elements and values worked from the text,
and no independent implementation has checked it. Two points of version 4 are
read from ICC.1:2022 (profile version 4.4) instead, because it corrects them:
parametric function type 4, and negative values in a matrix column. Nothing else
is read from that edition. Clause and page references below are to ICC.1:2010,
by PDF page, unless they name another text.

It converts one colour at a time, to these three outputs only. It does not
convert to another profile's device values or write profiles. On request it also
applies the black-point compensation of ISO 18619:2015, under
[Black-point compensation](#black-point-compensation). The codec uses it to
[present images with ICC profiles](https://github.com/emuella/emuella-j2k/blob/main/docs/jp2-presentation.md#any-icc-profile),
within the limits stated there.

## Use

`Profile::parse` takes exactly one whole profile, checks its header and tag
table, and borrows it. `Profile::header` reports the class, colour space, PCS
and version. `Profile::transform` chooses the profile's transform for a
rendering intent, and `Transform::evaluate` takes one device value for each of
`Transform::inputs` channels and gives a `PcsColour`. That converts with
`to_xyz`, `to_linear_srgb` or `to_srgb`.
`Profile::transform_with_black_point_compensation` gives a `Transform` that also
adjusts the profile's black.

Device values are 0 to 1, so an unsigned `B`-bit sample is divided by `2^B - 1`
first (6.5, page 33, and A.4, pages 97 to 98). This holds for L\*a\*b\* data
too: a value of 0 is the least value that the channel's encoding holds, and 1
the greatest. Channels are in the order of Table 38 (page 67), such as C, M, Y
and K.

The parts are available alone. `Profile::matrix_model` and `Profile::grey_model`
read one model even when the profile holds tags that rank above it.
`Profile::tag` returns one tag's element, `Curve::parse` reads a curve element,
and `Lut::parse` a lookup-table element. `Lut::evaluate` gives three encoded PCS
values of 0 to 1, which a `Transform` decodes.

## Design

- **Three steps.** Parsing validates structure only, a model reads and checks
  its own elements, and evaluation cannot fail. A defect in a tag that nothing
  reads does not refuse the profile.
- **PCS values, not encodings.** A model's `PcsColour` holds colorimetric XYZ or
  L\*a\*b\* in double precision, relative to the PCS white point. Clause 6.3.4
  separates the PCS from its encodings, so nothing is rounded or clipped to an
  encoding here. Conversions stay in double precision, and only sRGB, whose
  encoding is defined for 0 to 1, clips. XYZ and linear sRGB can therefore have
  components below 0, and linear sRGB above 1, for colours outside the gamut.
- **Own arithmetic.** Curves use addition, multiplication, division and this
  package's power function, all on IEEE 754 doubles. Results do not depend on a
  platform's mathematics library. `emuella-j2k-core` renders restricted
  profiles with the same functions, so `src/math.rs` is public but hidden from
  the documentation. It is not part of this package's interface.
- **Multilinear interpolation.** The text gives no method for points between a
  grid's points. It requires only that the data of a dimension with two grid
  points suit linear interpolation (pages 67, 70 and 72). This reader
  interpolates linearly along every dimension, for any number of channels.
  Within a grid cell the result is therefore linear in each channel while the
  others are fixed, which is what that rule assumes. Interpolating
  over simplexes, such as tetrahedra, reads fewer grid points but lacks that
  property, and a grid of many channels has room for only a few points in each
  dimension.
- **Bounded work.** Parsing a profile allocates nothing. A table curve reserves
  two bytes for each entry that is present in its element, fallibly, so a model
  or lookup table holds at most three times the size of the profile and a
  fixed-size record for each curve. A multidimensional table is not copied: a
  `Lut` borrows it, after checking that all of it is present. Reading a tag
  scans the tag table once, and evaluating a curve takes constant time.
  Evaluating a lookup table reads at most two to the power of its inputs grid
  points: 16 for CMYK, and 32,768 for the most channels, 15. A caller that
  converts many pixels must bound the total.

## Colour conversion

`Profile::transform` applies the precedence of 8.10.2 (page 47):

1. The lookup-table tag of the intent (Table 25, page 48): `A2B0` for the
   perceptual intent, `A2B1` for both colorimetric intents and `A2B2` for
   saturation.
2. `A2B0`.
3. The grey or matrix model, for the classes to which clause 8 gives one.

A tag that this order chooses and that is not valid refuses the transform; the
next one is not tried. The order starts with the floating-point tags `D2B0` to
`D2B3`, which 8.10.2 lets a reader pass over when it does not support them. A
profile that has such a tag and no other transform for the intent is refused by
name.

| Step | Conversion |
| --- | --- |
| Encoded XYZ | Table 11 (page 32): the code 8000h is 1.0, for `lut16Type` and `lutAToBType`. |
| Encoded L\*a\*b\* | Tables 12 and 13 (page 32) for `lut8Type` and `lutAToBType`: the greatest code is 100 and 127, and the least 0 and -128. Tables 39 and 40 (pages 67 to 68) for `lut16Type`: the legacy encoding, whose code FF00h is 100 and 127. Its codes for L\* above 100 are read as 100, since page 68 bars those values, and its codes for a\* and b\* above 127 are kept, since the same page calls them valid. |
| L\*a\*b\* to XYZ | The inverse of A.3 (pages 96 to 97), relative to the PCS white point. Its straight piece continues below zero, as 6.4 (page 33) requires of unclipped values. |
| ICC-absolute colorimetric | Equations 4 to 6 (6.3.2.2, page 28): XYZ is multiplied by the media white point, `wtpt`, over the PCS white point. The other intents do not read `wtpt`. |
| XYZ to linear sRGB | ISO/IEC 15444-1:2024 Equation J-7 (PDF page 203), a matrix that includes the chromatic adaptation from D50 to the white of sRGB. |
| Linear sRGB to sRGB | Each component is clipped to 0 to 1 and encoded by Equation J-8 of the same standard (PDF page 204). |

The sRGB conversion is the one that core's `restricted_icc` module uses. J.8.3
is informative and gives its matrix to four decimal places, so the PCS white
point becomes linear values within 0.0006 of 1.

The legacy encoding belongs to the PCS side of a `lut16Type` only (page 67).
L\*a\*b\* device data does not use it.

A profile's PCS values are already adapted to D50 (6.2.1, NOTE 1, page 26), so
the `chad` tag, which records that adaptation, is not read.

Three points of the text needed a choice:

- **Grey output profiles.** Clause 8.5.3 (page 45) requires `kTRC` in them and
  states its model, while Table 25 marks the tag undefined for the class, which
  9.1 (page 47) explains as leaving its use to the implementation. This reader
  uses it as 8.5.3 states, which 9.1 permits, for each intent that has no lookup
  table.
- **ColorSpace profiles.** Clause 8.7 (pages 45 to 46) requires `A2B0` and
  offers no other model, so curves and matrix columns in one are not used.
  Fields that are irrelevant to the class may be zero (7.2.1, NOTE 2, page 35,
  and 8.7), without a list of them. A zero illuminant is accepted for this class
  only. The PCS white point is D50 in any case.
- **Display profiles.** Page 57 fixes a display's media white point as the PCS
  illuminant. The ICC-absolute intent refuses one that is not, to the same
  rounding as the header's illuminant.

## Black-point compensation

A device's darkest colour seldom has a luminance of 0, so a plain conversion
shows it as dark grey. `Profile::transform_with_black_point_compensation`
follows ISO 18619:2015 and maps that colour's luminance to 0. No other function
does this. Clause and page references in this section are to ISO 18619:2015, by
PDF page, unless they name another text.

1. **Find the black point.** It depends on the profile and the intent only
   (4.2.3, page 10). For grey and RGB data it is the darker of the two colours
   with every channel at one end of its range (4.2.2.2, page 9). For L\*a\*b\*
   data it is the colour of the device values for 0, 0, 0. For CMYK data it is
   the colour of the inks that the profile's own transform from the PCS gives for
   L\*a\*b\* 0, 0, 0 under the perceptual intent, whatever intent was asked
   for. A CMYK profile without a transform from the PCS cannot say, so there it
   is the darkest of no ink, all four inks, black alone, and the other three
   without black.
2. **Limit it.** Its L\* is at most 50, and its a\* and b\* are taken as 0.
3. **Scale XYZ** (4.2.6 and 4.2.7, pages 16 to 17). With `Y` for the luminance
   of the black point, every X, Y and Z is multiplied by `s = 1 / (1 - Y)`, and
   `1 - s` of the PCS white point is added. White therefore does not move, and
   the black point's luminance becomes 0. PCSLAB colours become XYZ first.

The text states steps 1 and 2 in L\*. L\* rises with luminance, so this package
compares and limits luminances instead, and never computes L\*.

The text also finds a black point for the destination, with a curve fit when a
lookup table defines the destination (4.2.4 and 4.2.5, pages 10 to 16). None of
the outputs here has a lookup table, so nothing is fitted. sRGB is defined by a
matrix and is black at XYZ 0.

These points needed a choice:

- **XYZ outputs.** The text describes a destination profile, and D50 XYZ and
  linear sRGB are not one. They use the black of sRGB, 0, so that the three
  outputs show the same colours.
- **A black point below 0.** A matrix with negative columns can give one. It
  counts as 0, so that nothing changes.
- **Colours darker than the black point.** They keep the same scale and so have
  negative luminances. Only sRGB clips.
- **The perceptual transform of CMYK.** By ICC.1:2010 8.10.2 (page 47) it is
  `B2A0`, a `lut16Type`, `lut8Type` or, in version 4, `lutBToAType` (9.2.6, page
  49). A profile with `B2A1` or `B2A2` but no `B2A0` lacks a tag that it must
  have for an output profile (8.5.2, page 44) and is refused. So is one whose
  only transforms from the PCS are the floating-point tags `B2D0` to `B2D3`,
  which version 2 does not define and which are ignored there. The inks are used
  as they are interpolated, not rounded to a stored precision.

The ICC-absolute colorimetric intent and the other data colour spaces are outside
ISO 18619:2015 (4.1, page 8), and are refused by name.

This is implemented from the text and self-checked, like the rest.

## Version 2

A profile whose major version is 2 is read by ICC.1:2001-04, whatever its minor
version. No earlier edition is read. Annex F (pages 101 to 102) says that the PCS
encodings did not change, but also that profile version 2.2 gave every
`curveType` tag the same rule for tables of no entries and one entry. A profile
from before version 2.2 may have been written under another rule, and is still
read by this one. Page references in this section are to ICC.1:2001-04, by PDF
page.

The two texts agree on most of what this package evaluates: the tag table (6.2,
pages 26 to 27), `curveType` (6.5.3, page 50), `lut16Type` and `lut8Type` (6.5.7
and 6.5.8, pages 53 to 59), the grey and matrix models (6.3.1 to 6.3.3, pages 28
to 34), the choice of tag for an intent (0.8, pages 12 to 13, and Table 20, page
28), the 16-bit and 8-bit PCS encodings (A.1, pages 75 to 76) and the equations
of the ICC-absolute intent (A.1, page 75). A profile that uses only these
converts to the same values under either version. The rest of this README
applies to version 2 as well, except for these differences:

| Subject | Version 2 |
| --- | --- |
| Size (6.1.1, page 21) | The size field is still the exact length, but need not be a multiple of four. |
| Reserved bytes (Table 9, page 21) | Bytes 84 to 127 are reserved without a value, so they are not checked. |
| Rendering intent (6.1.11, pages 25 to 26) | Only the lower 16 bits of the header field are the ICC's, so the others are ignored. |
| Curves (6.4.5, 6.4.19 and 6.4.21, pages 39 to 42) | `curveType` only. A `parametricCurveType` is malformed. |
| Lookup tables (6.4.1 to 6.4.3, pages 38 to 39) | `lut16Type` or `lut8Type` only. A `lutAToBType` is malformed, and so is a `lutBToAType` in `B2A0` (6.4.6, page 39). |
| Lookup-table matrix (6.5.7 and 6.5.8, pages 55 and 58) | It applies to any input in the XYZ colour space, so a profile whose data colour space is XYZ may have one other than the identity. It multiplies the clipped device values, and the input tables clip its results. `Lut::parse`, which does not know the profile, accepts the identity only. |
| Matrix model (6.3.1.2 and 6.3.2.2, pages 29 to 33) | Any three-component input profile, but only RGB display profiles. |
| Matrix columns (5.3.10 and 6.5.26, pages 18 and 72) | Values are non-negative. The exception below is read from an edition for version 4, so it does not extend to version 2. |
| Display white point (A.3.1.1, page 77) | The PCS white point is only recommended, for a viewer who adapts to the display. The ICC-absolute intent therefore applies its equations to any `wtpt`, and gives the colours of a display that states another white with that cast. |
| `D2B0` to `D2B3` | Not defined, so these tags are ignored and never named as the reason for a refusal. |

The text of version 2 needed four choices, which version 4 states:

- **Sampled curves.** Page 50 gives the entries of a `curveType` without their
  spacing or a method between them. They are spaced uniformly and interpolated
  linearly, as in version 4.
- **Grey profiles with a PCS of L\*a\*b\*.** Page 42 describes `kTRC` for
  PCSXYZ. Here its value is the achromatic channel of either PCS, as 6.3.1.1
  (page 28) puts it: 0 to 100 of L\*, with a\* and b\* of 0.
- **The ICC-absolute scale.** A.3.1.4 (page 78) puts the destination's media
  white point over the source's, but the equations of A.1 (page 75), applied to
  a source and then inverted for a destination, give the inverse of that ratio.
  The equations are followed, as in version 4.
- **A tag that is absent.** Clause 6.3 (page 27) leaves the use of a profile
  that lacks an optional tag to the reader. The order of
  [Colour conversion](#colour-conversion) applies.

## What is read

| Element | Reading |
| --- | --- |
| Header (7.2, pages 35 to 40) | Size, version, class, data colour space, PCS, file signature, rendering intent, PCS illuminant and reserved bytes. The other fields are not read, and the profile ID is not verified. |
| Tag table (7.3, pages 40 to 41) | Entries in any order. Tags may share an element, which 8.2 (page 42) allows between rendering intents and no clause forbids elsewhere. |
| `curveType` (10.5, pages 63 to 64) | No entries: identity. One: a `u8Fixed8Number` exponent. Two or more: entries spaced uniformly over 0 to 1 with linear interpolation. |
| `parametricCurveType` (10.16, pages 85 to 86) | Function types 0 to 3, and type 4 as ICC.1:2022 Table 68 states it (10.18, PDF page 85). |
| `XYZType` (10.29, page 94) | The one `XYZNumber` of a matrix column or of the media white point (9.2.34, pages 56 to 57). |
| `lut16Type` (10.8, pages 65 to 68) and `lut8Type` (10.9, pages 68 to 70) | Input tables, a multidimensional table (CLUT) with the same number of grid points in each dimension, and output tables, for 1 to 15 inputs and three outputs. |
| `lutAToBType` (10.10, pages 70 to 73) | The four permitted combinations of "A" curves, CLUT, "M" curves, matrix and "B" curves, for 1 to 15 inputs and three outputs. Grid sizes may differ between dimensions, CLUT values have one or two bytes, and parts may share data. |
| `lutBToAType` (10.11, pages 73 to 75) | Only the `B2A0` of a CMYK profile, for black-point compensation: the two permitted combinations that have a CLUT, "B" curves, CLUT and "A" curves, without or with a matrix and "M" curves between the first two. `lut16Type` and `lut8Type` are read there too, with four outputs. The matrix of these may be other than the identity with PCSXYZ (pages 66 and 70). |
| Grey model (F.2, page 121) | The value of `kTRC` scales the PCS white point: XYZ 0.9642, 1, 0.8249 or L\*a\*b\* 100, 0, 0 (Table 14, page 32). |
| Matrix model (F.3, pages 121 to 122) | The three curves' values weight the three matrix columns. |

A curve's argument and value are clipped to 0 to 1, the domain and range of
both curve types. The same holds for the tables of `lut8Type` and `lut16Type`,
which are interpolated linearly like a sampled curve, and for the result of a
`lutAToBType` matrix (10.10.5).

Table 65 prints the power piece of function types 1 to 3 as applying at and
above the threshold, and the other piece as applying strictly above it, which
leaves nothing for values below. This reader applies the power piece at and
above the threshold, which is `-b/a` for types 1 and 2 and `d` for type 3, and
the other piece below it.

The same table lists seven parameters for function type 4, `g` to `f`, but its
printed function uses six and leaves out `e`. ICC.1:2022 states the function in
full and says that its table replaces the earlier one. This reader follows it
for type 4: `(aX + b)^g + e` at and above `d`, and `cX + f` below.

Clause 10.29 requires the values of an `XYZType` to be non-negative. ICC.1:2022
says that PCSXYZ values can be negative (foreword, PDF page 4) and drops the
rule (10.31, PDF page 93). This reader accepts negative values in a matrix
column, and still refuses them in the media white point.

Page 69 gives 255 as the number of entries that spaces the input and output
tables of a `lut8Type`, while Table 41 and page 70 give them 256 entries. This
reader spaces 256 entries by 1/255, so that the first is at 0 and the last at 1
as page 69 also requires.

## What is refused

`Error::Unsupported` names a profile that may be valid but is not evaluated:

- a major version other than 2 and 4;
- DeviceLink, Abstract and NamedColor profiles. Images cannot embed the first
  two (8.6 and 8.8, pages 45 to 46), and a NamedColor profile has no model of
  device values;
- a parametric function type other than 0 to 4;
- a lookup table without exactly three outputs, which no transform from device
  values to the PCS has;
- a rendering intent for which the profile has no transform, when it has any of
  the floating-point tags `D2B0` to `D2B3`;
- black-point compensation for the ICC-absolute colorimetric intent, or for data
  other than grey, RGB, CMYK and L\*a\*b\*;
- black-point compensation of a CMYK profile whose only transforms from the PCS
  are the floating-point tags `B2D0` to `B2D3`;
- a `lut8Type` in a profile with PCSXYZ, which has no 8-bit encoding (page 69);
- the matrix model of a profile that is not an input or display profile with
  three-component data and PCSXYZ (8.3.3, 8.4.3 and F.3);
- the grey model of a profile that is not an input, display or output profile
  of grey data (8.3.4, 8.4.4 and 8.5.3).

The last two are for `matrix_model()` and `grey_model()` only: `Profile::transform`
passes over a model that does not suit the profile, and gives `Error::MissingTag`
for `A2B0` when nothing else is left.

`Error::Truncated` and `Error::Malformed` name data that contradicts the text,
which [Version 2](#version-2) changes in places:

- a profile whose length differs from its size field or is not a multiple of
  four;
- a header value outside its table, a nonzero reserved byte in the header, or
  a PCS illuminant that does not round to 0.9642, 1.0 and 0.8249, except zero in
  a ColorSpace profile;
- an element type or a negative matrix column that version 2 does not have;
- a tag that is misaligned, starts inside the header or tag table, or ends
  after the profile;
- a tag that is asked for and appears twice in the tag table;
- an element whose type does not suit its tag, whose reserved bytes are not
  zero, or whose size differs from its contents (7.3.5 excludes padding from
  the size). The size of a `lutAToBType` is checked only against the parts that
  its offsets name;
- a parametric curve with `g <= 0`, `a <= 0` or `d < -b/a`, which the notes on
  pages 85 and 86 leave undefined;
- a lookup table with no inputs or more than 15 (Table 38, page 67), or with
  fewer than two grid points in a dimension, which gives no spacing;
- a `lut8Type` or `lut16Type` with a matrix other than the identity. Only
  PCSXYZ input permits one (pages 66 and 70), and device values are not that;
- a `lut16Type` with fewer than 2 or more than 4096 entries in a table (page
  66);
- a `lutAToBType` with a combination of parts that 10.10.1 does not permit, a
  misaligned part, no CLUT although its inputs do not number three, or CLUT
  values of neither one nor two bytes;
- a lookup table in a profile whose data colour space has another number of
  channels, and a `B2A0` read for black-point compensation without exactly three
  inputs and four outputs;
- a media white point with a negative value (10.29), and a display profile's
  media white point that is not the PCS illuminant.

`Error::MissingTag` names a tag the transform or model needs: `A2B0` where the
class offers nothing else, a curve or matrix column, `wtpt` for the
ICC-absolute intent, or `B2A0` for black-point compensation of a CMYK profile
that has another transform from the PCS. `Error::OutOfMemory` means curves that
could not be stored.

Some rules do not affect these results and are not enforced: the presence of
required tags that a transform does not read, such as the description and
copyright (8.2, page 41), and the order, contiguity and pad bytes of elements
(7.1 and 7.4) and of the parts of a `lutAToBType` (10.10).

## Checks

`cargo test -p emuella-j2k-icc` covers worked values of curves, models and
lookup tables at and between grid points, up to 15 channels; worked colours for
each encoding, data colour space, rendering intent and output, and each choice
of tag; each refusal; every truncation of two profiles and three lookup tables;
and every single-byte change to four profiles and to the first 320 bytes of the
lookup tables. For version 2 it covers worked colours of matrix, grey, CMYK and
other lookup-table profiles, each difference in the table above, equal results
from the same profile marked as either version, and every truncation of and
single-byte change to four profiles. For black-point compensation it covers
worked colours for each data colour space, PCS, intent, version and type of
`B2A0`, the limit at L\* 50, each refusal, and every truncation and changed bytes
of three `B2A0` tables. The `icc_profile` target of the
[codestream fuzz workspace](https://github.com/emuella/emuella-j2k/blob/main/crates/emuella-j2k-codestream/fuzz/Cargo.toml) parses arbitrary
bytes as a curve, as a lookup table, as a profile, and as the tag table and
elements that follow a valid header of version 2 or 4. It also builds lookup
tables of each type with a valid layout and the bytes as their contents, alone
and in a profile of each version and PCS. It converts under every intent, with
and without black-point compensation, to every output. It checks that every
result is finite, and that curves, lookup tables and sRGB stay within 0 to 1.
With `cargo-fuzz` and a nightly toolchain, run it from
`crates/emuella-j2k-codestream`:

```sh
cargo +nightly fuzz run icc_profile
```
