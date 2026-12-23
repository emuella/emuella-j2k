# emuella-j2k-icc

This dependency-free Rust package reads ICC profiles of major version 4 within
stated bounds and evaluates their grey and three-component matrix models, and
their lookup-table elements, from device values to the profile connection space
(PCS). It is `no_std` with `alloc` and contains no unsafe code.

Its authority is ICC.1:2010 (profile version 4.3), read from the reviewed
retrieval revision `f5cfea6325d627acd80467b4193ebdde46bf055c`. It is implemented
from that text and self-checked: its tests use hand-built elements and values
worked from the text, and no independent implementation has checked it. Clause
and page references below are to that specification, by PDF page.

It does not yet convert a lookup table's encoded output to a PCS colour, choose
between a profile's models, apply a rendering intent, or convert to an output
colour space. The codec does not use it yet.

## Use

`Profile::parse` takes exactly one whole profile, checks its header and tag
table, and borrows it. `Profile::header` reports the class, colour space, PCS
and version. `Profile::matrix_model` and `Profile::grey_model` read the tags of
one model, and `evaluate` on the result gives a `PcsColour`. Device values are
0 to 1, so an unsigned `B`-bit sample is divided by `2^B - 1` first.

A model that a profile supports is not always the one to use. Clause 8.10.2
(page 47) ranks a profile's lookup-table tags above its matrix or grey curves,
and these functions do not apply that order. `Profile::tag` shows which tags are
present.

`Curve::parse` reads one curve element on its own, and `Lut::parse` one
lookup-table element, such as the one that `Profile::tag` returns for `A2B0`,
`A2B1` or `A2B2`. `Lut::evaluate` takes one device value for each of
`Lut::inputs` channels and gives three encoded PCS values of 0 to 1.
`Lut::lut_type` decides the encoding: a `lut16Type` uses a legacy one for
L\*a\*b\* (10.8, pages 67 to 68), and a `lut8Type` has none for XYZ (10.9,
page 69). The caller must check that the inputs match the profile's data colour
space.

## Design

- **Three steps.** Parsing validates structure only, a model reads and checks
  its own elements, and evaluation cannot fail. A defect in a tag that nothing
  reads does not refuse the profile.
- **PCS values, not encodings.** A model's `PcsColour` holds colorimetric XYZ or
  L\*a\*b\* in double precision, relative to the PCS white point. Clause 6.3.4
  separates the PCS from its encodings, so nothing is rounded or clipped to an
  encoding here.
- **Own arithmetic.** Curves use addition, multiplication, division and this
  package's power function, all on IEEE 754 doubles. Results do not depend on a
  platform's mathematics library. `src/math.rs` holds the functions of
  `emuella-j2k-core`'s private `restricted_icc` module, unchanged; core's copy
  goes when core uses this package.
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

## What is read

| Element | Reading |
| --- | --- |
| Header (7.2, pages 35 to 40) | Size, version, class, data colour space, PCS, file signature, rendering intent, PCS illuminant and reserved bytes. The other fields are not read, and the profile ID is not verified. |
| Tag table (7.3, pages 40 to 41) | Entries in any order. Tags may share an element, which 8.2 (page 42) allows between rendering intents and no clause forbids elsewhere. |
| `curveType` (10.5, pages 63 to 64) | No entries: identity. One: a `u8Fixed8Number` exponent. Two or more: entries spaced uniformly over 0 to 1 with linear interpolation. |
| `parametricCurveType` (10.16, pages 85 to 86) | Function types 0 to 3. |
| `XYZType` (10.29, page 94) | A matrix column's one `XYZNumber`. |
| `lut16Type` (10.8, pages 65 to 68) and `lut8Type` (10.9, pages 68 to 70) | Input tables, a multidimensional table (CLUT) with the same number of grid points in each dimension, and output tables, for 1 to 15 inputs and three outputs. |
| `lutAToBType` (10.10, pages 70 to 73) | The four permitted combinations of "A" curves, CLUT, "M" curves, matrix and "B" curves, for 1 to 15 inputs and three outputs. Grid sizes may differ between dimensions, CLUT values have one or two bytes, and parts may share data. |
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

Page 69 gives 255 as the number of entries that spaces the input and output
tables of a `lut8Type`, while Table 41 and page 70 give them 256 entries. This
reader spaces 256 entries by 1/255, so that the first is at 0 and the last at 1
as page 69 also requires.

## What is refused

`Error::Unsupported` names a profile that may be valid but is not evaluated:

- a major version other than 4;
- DeviceLink, Abstract and NamedColor profiles. Images cannot embed the first
  two (8.6 and 8.8, pages 45 to 46), and a NamedColor profile has no model of
  device values;
- parametric function type 4. Table 65 lists seven parameters for it, `g` to
  `f`, but its printed function uses six and leaves out `e`, so the text does
  not state how to evaluate it;
- a lookup table without exactly three outputs, which no transform from device
  values to the PCS has;
- the matrix model of a profile that is not an input or display profile with
  three-component data and PCSXYZ (8.3.3, 8.4.3 and F.3);
- the grey model of a profile that is not an input, display or output profile
  of grey data (8.3.4, 8.4.4 and 8.5.3).

`Error::Truncated` and `Error::Malformed` name data that contradicts the text:

- a profile whose length differs from its size field or is not a multiple of
  four;
- a header value outside its table, a nonzero reserved byte in the header, or
  a PCS illuminant that does not round to 0.9642, 1.0 and 0.8249;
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
- a matrix column with a negative value (10.29).

`Error::MissingTag` names a tag the model needs, and `Error::OutOfMemory`
curves that could not be stored.

Some rules do not affect these results and are not enforced: the presence of
required tags that no model reads, such as the description, copyright and media
white point (8.2, page 41), and the order, contiguity and pad bytes of elements
(7.1 and 7.4) and of the parts of a `lutAToBType` (10.10).

## Checks

`cargo test -p emuella-j2k-icc` covers worked values of curves, models and
lookup tables at and between grid points, up to 15 channels; each refusal; every
truncation of two profiles and three lookup tables; and every single-byte change
to the profiles and to the first 320 bytes of the lookup tables.
The `icc_profile` target of the
[codestream fuzz workspace](../emuella-j2k-codestream/fuzz/Cargo.toml) parses
arbitrary bytes as a curve, as a lookup table, as a profile, and as the tag table
and elements that follow a valid header. It also builds lookup tables of each
type with a valid layout and the bytes as their contents. It checks that every
result is finite, and that curves and lookup tables stay within 0 to 1. With
`cargo-fuzz` and a nightly toolchain, run it from
`crates/emuella-j2k-codestream`:

```sh
cargo +nightly fuzz run icc_profile
```
