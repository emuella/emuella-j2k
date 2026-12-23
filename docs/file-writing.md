# Writing JP2 and JPH files

`wrap_codestream` puts a codestream that already exists in a JP2 or JPH file,
and `encode_general_file` encodes an image with the
[general encoder](general-encode.md) straight into one. Each has an `_into`
form that appends to a `Vec<u8>`, which keeps what it held on any error. The
code is `file_writer` in `emuella-j2k-core`.

The other encoders that write JP2 or JPH, listed in the
[profile guide](supported-profiles.md#i-want-to-encode-an-image), keep their
own code and output bytes.

Clauses and pages are those of ISO/IEC 15444-1:2024, PDF pages, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`. Those that name Part 15
are of ISO/IEC 15444-15:2019, retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`, and those that name ICC are of
ICC.1:2010, retrieval revision `f5cfea6325d627acd80467b4193ebdde46bf055c`.

## The file

`FileWriteOptions::new(format, color)` chooses the kind of file and what its
colour specification says. The boxes are, in order:

| Box | Contents |
|---|---|
| Signature | As I.5.1 fixes it (PDF page 166). |
| File type | Brand `jp2 ` or `jph `, minor version 0, and that brand as the one entry of the compatibility list (I.5.2, PDF page 167; Part 15 D.3, PDF page 62). |
| JP2 header: image header | Size, component count and depth from the codestream's SIZ marker segment, compression type 7, and zero for `UnkC` and `IPR` (I.5.3.1, PDF pages 168 to 170). |
| JP2 header: bits per component | Only where components differ in precision or sign, and `BPC` is then 255 (I.5.3.2, PDF page 171). |
| JP2 header: colour specification | One, with `PREC` and `APPROX` zero (I.5.3.3, PDF pages 171 to 173). |
| Contiguous codestream | The codestream, byte for byte (I.5.4, PDF page 181). |

The size in the image header is that of the image area on the reference grid,
whatever the sampling of the components. A codestream box longer than a 32-bit
length allows takes the 64-bit one (I.4, PDF pages 164 and 165).

The writer decodes and converts nothing. A caller that names sYCC supplies
sYCC samples, and one that embeds a profile supplies samples in that profile's
colour space.

## Colour

| `FileColor` | Box | Components |
|---|---|---|
| `Grayscale` | `METH` 1, `EnumCS` 17 | 1 |
| `Srgb` | `METH` 1, `EnumCS` 16 | 3 |
| `Sycc` | `METH` 1, `EnumCS` 18 | 3 |
| `RestrictedIccProfile` | `METH` 2 | 1 or 3 |
| `AnyIccProfile` | `METH` 3, in a JPH file only | As many as the profile's data colour space has channels |

### The ICC profiles that a JP2 file may hold

I.3.2 (PDF pages 162 and 163) and Table I.9 (PDF page 172) admit four kinds of
profile: Monochrome Input, Three-Component Matrix-Based Input, Monochrome
Display and Three-Component Matrix-Based Display. Such a profile takes samples
to its connection space through one curve, or through three curves and a matrix.
The connection space must be XYZ, and every tag that ICC requires of its kind
must be there. `RestrictedIccProfile` checks each of these, in a JP2 and in a
JPH file, and refuses anything else with an error that names it:

- the output, DeviceLink, ColorSpace, Abstract and NamedColor classes;
- a connection space of Lab;
- data of other than one or three channels, or, in a display profile of major
  version 2 with a matrix, other than `RGB `;
- a missing or repeated `desc`, `cprt` or `wtpt` tag (ICC 8.2, PDF page 41),
  `kTRC` tag of a Monochrome profile, or `rXYZ`, `gXYZ`, `bXYZ`, `rTRC`, `gTRC`
  or `bTRC` tag of a matrix profile (ICC 8.3 and 8.4, PDF pages 42 to 44);
- a curve tag that is not a whole `curveType` or, in a profile of major version
  4, `parametricCurveType`, and a matrix column that is not a whole `XYZType`;
- a transform tag, `A2B0` to `A2B2` or, in version 4, `D2B0` to `D2B3`; and
- a size field that is not the profile's length, a missing `acsp` signature, a
  major version other than 2 and 4, or a tag outside the profile.

The matrix profiles are not of RGB data alone: ICC offers them to any device of
three components that the model suits (ICC 8.3.3 and 8.4.3, PDF pages 42 to
44), and I.3.1 (PDF page 162) counts on spaces besides greyscale and RGB.

Two of these are readings of the text. ICC lets a matrix profile hold
transform tags too, and says that they take precedence over its curves and
matrix (ICC 8.10.2, PDF page 47). I.3.2 counts on the transform being curves
and a matrix alone, so the writer takes a profile with such a tag as outside
the four kinds. As for the version, the text cites ISO 15076-1 in its normative
references and the 1998 edition in Table I.11 (PDF page 173); the
[reader](jp2-presentation.md#restricted-icc) takes both majors for the same
reason. Version 2 does not define `parametricCurveType` or the `D2B0` to `D2B3`
tags, as the [ICC package](../crates/emuella-j2k-icc/README.md#version-2)
records. In a version 2 profile the writer refuses the first and passes over
the second.

### Any ICC profile in a JPH file

Part 15 D.4 (PDF pages 62 and 63) adds `METH` 3, for any input profile whatever
its class. `AnyIccProfile` takes the input, display, output and ColorSpace
classes with a connection space of XYZ or Lab and any data colour space of ICC
Table 19 (PDF page 37). The profile must have the tags that every profile has,
and a way from code values to the connection space: an `A2B0` tag, or the
curves, and matrix, of a Monochrome or Three-Component Matrix-Based profile,
which are then checked as for the restricted method. DeviceLink, Abstract
and NamedColor profiles have no such transform and are refused.

### What is not checked

A profile is written as given. The writer checks its kind and the structure
above, not the values of curves and matrices, the contents of an `A2B0` tag,
private tags, the illuminant or profile identifier, whether the profile needed
the `chad` tag that ICC 8.2 asks of some, or whether the profile suits the
image. A profile that it takes may therefore still be one that a reader
declines to render. This project's own reader, for one, renders `METH` 3 only
[on request](jp2-presentation.md#any-icc-profile), and of `METH` 2 profiles
[refuses](jp2-presentation.md#restricted-icc) without that request those of
three components other than RGB, and some for their values, such as a
`parametricCurveType` of function 4.

## What is refused

A contradiction is `J2kError::InvalidParameter`, whose `parameter` is the
option at fault:

| `parameter` | Refused |
|---|---|
| `format` | An HTJ2K codestream in a JP2 file, and any other in a JPH file (Table A.10, PDF page 43; Part 15 D.5, PDF page 63). One component with high-throughput code-blocks makes a codestream HTJ2K. |
| `header` | A `FileImageHeader` given with `with_header` whose size, component count, precision or sign differs from the codestream's. The writer needs no header; this is for a caller that has one to check. |
| `color` | More channels than components; a signed component; a component transform with colour that is not red, green and blue (I.5.3.6, PDF page 176); and a profile that its method does not admit. |

Table I.10 (PDF page 173) gives the enumerated colour spaces unsigned values
only, and advises against a component transform with sYCC. I.5.3.6 goes further
and has the image be RGB where the codestream uses one, which is the rule that
the writer applies. I.5.3.3 (PDF page 171) discourages signed samples with an
ICC profile and says that ICC does not define them, so the writer refuses those
as well.

A codestream with more components than its colour has channels is
`J2kError::Unsupported` (`ContainerBox`): the extra ones need a channel
definition box, which this writer does not write yet. Palettes, component
mapping, resolution, metadata boxes, more than one colour specification and an
image header that says the colour is unknown are not offered either. Neither is
a codestream whose Rsiz or CAP asks for more than Parts 1 and 15.

`wrap_codestream` parses the codestream's marker segments, as inspection does,
and refuses a malformed one, or one that this project's reader does not support.
`encode_general_file` does not ask the second of its own output. The codestream
must be complete, to its EOC marker, and nothing may follow that. A last
tile-part whose `Psot` is zero is complete if the codestream ends with the
marker (A.4.2, PDF page 39). Packet and code-block data is not decoded, so
damage there passes into the file. `encode_general_file` checks the options
against the image before it encodes, and checks the header against the
codestream it wrote. `max_output_bytes` counts the codestream alone.

## Evidence

`crates/emuella-j2k-test-support/tests/file_writing.rs` compares whole headers
with bytes worked by hand from the clauses above, for each format, colour
method and mixture of depths; reads the files back as components and as
rendered colour; and checks every refusal, each truncation of a codestream, and
damage to each byte of a codestream and of a profile. The profiles are
synthetic. The 64-bit box length is checked with a small limit in its place,
since the box that needs it is over 4 GiB.

As a check from outside, not kept in the repository, OpenJPEG 2.5.4 and FFmpeg
9.0.2 read 36 files of 96 by 80 samples written by `encode_general_file`:
greyscale and three components at 8, 12 and 16 bits, in both formats, with
every colour that the format and components admit. FFmpeg returned the samples
given for all 36, which at 12 bits it scales by 16. OpenJPEG did for the 30
that are not sYCC, and turned those into RGB. That says that the boxes lead
both to the codestream and its shape. It does not check what either makes of a
profile, and nothing outside this project has checked the refusals.
