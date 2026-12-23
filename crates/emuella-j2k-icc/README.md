# emuella-j2k-icc

This dependency-free Rust package reads ICC profiles of major version 4 within
stated bounds and evaluates their grey and three-component matrix models from
device values to the profile connection space (PCS). It is `no_std` with
`alloc` and contains no unsafe code.

Its authority is ICC.1:2010 (profile version 4.3), read from the reviewed
retrieval revision `f5cfea6325d627acd80467b4193ebdde46bf055c`. It is implemented
from that text and self-checked: its tests use hand-built profiles and values
worked from the text, and no independent implementation has checked it. Clause
and page references below are to that specification, by PDF page.

It does not yet read lookup-table tags, choose between a profile's models,
apply a rendering intent, or convert to an output colour space. The codec does
not use it yet.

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

`Curve::parse` reads one curve element on its own.

## Design

- **Three steps.** Parsing validates structure only, a model reads and checks
  its own elements, and evaluation cannot fail. A defect in a tag that nothing
  reads does not refuse the profile.
- **PCS values, not encodings.** `PcsColour` holds colorimetric XYZ or
  L\*a\*b\* in double precision, relative to the PCS white point. Clause 6.3.4
  separates the PCS from its encodings, so nothing is rounded or clipped to an
  encoding here.
- **Own arithmetic.** Curves use addition, multiplication, division and this
  package's power function, all on IEEE 754 doubles. Results do not depend on a
  platform's mathematics library. `src/math.rs` holds the functions of
  `emuella-j2k-core`'s private `restricted_icc` module, unchanged; core's copy
  goes when core uses this package.
- **Bounded work.** Parsing a profile allocates nothing. A table curve reserves
  two bytes for each entry that is present in its element, fallibly, so a model
  holds at most three times the size of the profile. Reading a tag scans the
  tag table once, and evaluating a curve takes constant time.

## What is read

| Element | Reading |
| --- | --- |
| Header (7.2, pages 35 to 40) | Size, version, class, data colour space, PCS, file signature, rendering intent, PCS illuminant and reserved bytes. The other fields are not read, and the profile ID is not verified. |
| Tag table (7.3, pages 40 to 41) | Entries in any order. Tags may share an element, which 8.2 (page 42) allows between rendering intents and no clause forbids elsewhere. |
| `curveType` (10.5, pages 63 to 64) | No entries: identity. One: a `u8Fixed8Number` exponent. Two or more: entries spaced uniformly over 0 to 1 with linear interpolation. |
| `parametricCurveType` (10.16, pages 85 to 86) | Function types 0 to 3. |
| `XYZType` (10.29, page 94) | A matrix column's one `XYZNumber`. |
| Grey model (F.2, page 121) | The value of `kTRC` scales the PCS white point: XYZ 0.9642, 1, 0.8249 or L\*a\*b\* 100, 0, 0 (Table 14, page 32). |
| Matrix model (F.3, pages 121 to 122) | The three curves' values weight the three matrix columns. |

A curve's argument and value are clipped to 0 to 1, the domain and range of
both curve types.

Table 65 prints both pieces of function types 1 to 3 as applying at and above
the threshold. This reader applies the power piece at and above the threshold,
which is `-b/a` for types 1 and 2 and `d` for type 3, and the other piece below
it.

## What is refused

`Error::Unsupported` names a profile that may be valid but is not evaluated:

- a major version other than 4;
- DeviceLink, Abstract and NamedColor profiles. Images cannot embed the first
  two (8.6 and 8.8, pages 45 to 46), and a NamedColor profile has no model of
  device values;
- parametric function type 4. Table 65 lists seven parameters for it, `g` to
  `f`, but its printed function uses six and leaves out `e`, so the text does
  not state how to evaluate it;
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
  the size);
- a parametric curve with `g <= 0`, `a <= 0` or `d < -b/a`, which the notes to
  10.16 leave undefined;
- a matrix column with a negative value (10.29).

`Error::MissingTag` names a tag the model needs, and `Error::OutOfMemory` a
curve that could not be stored.

Some rules do not affect these results and are not enforced: the presence of
required tags that no model reads, such as the description, copyright and media
white point (8.2, page 41), and the order, contiguity and pad bytes of elements
(7.1 and 7.4).

## Checks

`cargo test -p emuella-j2k-icc` covers worked curve and model values, each
refusal, every truncation of two profiles and every single-byte change to them.
The `icc_profile` target of the
[codestream fuzz workspace](../emuella-j2k-codestream/fuzz/Cargo.toml) parses
arbitrary bytes as a curve, as a profile, and as the tag table and elements that
follow a valid header, and checks that every result is finite. With
`cargo-fuzz` and a nightly toolchain, run it from
`crates/emuella-j2k-codestream`:

```sh
cargo +nightly fuzz run icc_profile
```
