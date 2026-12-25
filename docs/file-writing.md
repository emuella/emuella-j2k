# Writing JP2 and JPH files

`wrap_codestream` puts a codestream that already exists in a JP2 or JPH file,
and `encode_general_file` encodes an image with the
[general encoder](general-encode.md) straight into one. Each has an `_into`
form that appends to a `Vec<u8>`, which keeps what it held on any error. The
code is `file_writer` in `emuella-j2k-core`.

Both refuse a codestream with extensions of [Part
2](part2-encoding.md#refused-by-name), which these files do not hold.

The other encoders that write JP2 or JPH, listed in the
[profile guide](supported-profiles.md#i-want-to-encode-an-image), keep their
own code and output bytes. So does the writer of
[JPX files](jpx.md#writing-a-file), which admits the same ICC profiles.

Clauses and pages are those of ISO/IEC 15444-1:2024, PDF pages, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`. Those that name Part 15
are of ISO/IEC 15444-15:2019, retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`, and those that name ICC are of
ICC.1:2010, retrieval revision `f5cfea6325d627acd80467b4193ebdde46bf055c`.

## The file

`FileWriteOptions::new(format, color)` chooses the kind of file and what its
colour specification says. `with_palette`, `with_channels`, `with_resolution`
and `with_metadata` add the optional boxes. The boxes are, in order:

| Box | Contents |
|---|---|
| Signature | As I.5.1 fixes it (PDF page 166). |
| File type | Brand `jp2 ` or `jph `, minor version 0, and that brand as the one entry of the compatibility list (I.5.2, PDF page 167; Part 15 D.3, PDF page 62). |
| JP2 header: image header | Size, component count and depth from the codestream's SIZ marker segment, compression type 7, 1 for `IPR` where the file has an Intellectual Property box and otherwise zero, and zero for `UnkC` unless the colour is unspecified (I.5.3.1, PDF pages 168 to 170). |
| JP2 header: bits per component | Only where components differ in precision or sign, and `BPC` is then 255 (I.5.3.2, PDF page 171). |
| JP2 header: colour specification | One, with `PREC` and `APPROX` zero (I.5.3.3, PDF pages 171 to 173), or none in a JPH file whose colour is unspecified. |
| JP2 header: palette and component mapping | Both, where a palette is given (I.5.3.4 and I.5.3.5, PDF pages 174 to 176). |
| JP2 header: channel definition | Where channels are defined (I.5.3.6, PDF pages 176 to 178). |
| JP2 header: resolution | Where one is given, with the capture resolution before the default display resolution (I.5.3.7, PDF pages 178 to 181). |
| Contiguous codestream | The codestream, byte for byte (I.5.4, PDF page 181). |

The size in the image header is that of the image area on the reference grid,
whatever the sampling of the components. A codestream box longer than a 32-bit
length allows takes the 64-bit one (I.4, PDF pages 164 and 165). The boxes of
the JP2 header follow the order of Figure I.7 (PDF page 168).

The writer decodes and converts nothing. A caller that names sYCC supplies
sYCC samples, one that embeds a profile supplies samples in that profile's
colour space, and one that says that opacity is premultiplied supplies samples
that it has already multiplied.

## Colour

| `FileColor` | Box | Colours |
|---|---|---|
| `Grayscale` | `METH` 1, `EnumCS` 17 | 1 |
| `Srgb` | `METH` 1, `EnumCS` 16 | 3 |
| `Sycc` | `METH` 1, `EnumCS` 18 | 3 |
| `RestrictedIccProfile` | `METH` 2 | 1 or 3 |
| `AnyIccProfile` | `METH` 3, in a JPH file only | As many as the profile's data colour space has channels |
| `CodePoints` | `METH` 5, in a JPH file only | 3 |
| `Unspecified` | None, and `UnkC` 1, in a JPH file only | 0 |

`CodePoints` has the [code points](colour-code-points.md) of Rec. ITU-T H.273 |
ISO/IEC 23091-2 (Part 15 D.4.3, PDF page 63). A value that ISO/IEC 23091-2:2025
reserves is refused. One that it calls unspecified is written, as is one that
this project does not render. The components are red, green and blue where
MatrixCoefficients is 0, which alone may have a component transform, and
otherwise luma and two differences. Their bit depths are not compared with what the
matrix needs.

A JP2 file must have a colour specification (I.5.3, PDF page 168). A JPH file
may go without if its image header says that the colour is unknown, and its
colour is then unspecified (Part 15 D.2, PDF page 62). A reader can return its
components, and this project's
[renders none](jp2-presentation.md#jph).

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

The [reader](jp2-presentation.md#restricted-icc) and writer accept the same
three-component data spaces for each class and version. ICC 8.3.3 and 8.4.3
(PDF pages 42 to 44) allow any such space that the matrix model suits.
ICC.1:2001-04 6.3.1.2 and 6.3.2.2 (PDF pages 29–30 and 32–33) give version 2
the same freedom for Input profiles and restrict Display matrices to RGB.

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
declines to render. This project's reader renders `METH` 3 only
[on request](jp2-presentation.md#any-icc-profile). Some
[`METH` 2 profiles](jp2-presentation.md#restricted-icc) also need that
request, such as those with a `parametricCurveType` of function 4 or a
negative matrix entry.

## Channels

A channel is a component of the codestream or, in a file with a palette, one
that the palette's mapping makes. Without channel definitions the channels are
the colours of the colour specification, in their order, and there must be as
many. In a file of unspecified colour there may be any number, and nothing says
what they are.

### Palettes and component mapping

A `FilePalette` has 1 to 255 columns, each of 1 to 38 bits and signed or
unsigned; 1 to 1024 entries, given entry by entry with a value for every
column; and a mapping. Each value must fit its column. It is stored in the low
bits of as few whole bytes as hold the column's bits, with zeros above (Table
I.12, PDF page 174), and a negative one in two's complement at the width of its
column.

The mapping lists where each channel comes from: `FileChannelSource::Component`
for the samples of a component, or `FileChannelSource::Palette` for the entries
of a column that the samples of a component index. A component or column may
serve several channels or none. The palette and component mapping boxes need
each other, so the mapping is part of the palette.

A sample is an index, counted from 0. The writer does not decode samples, and so
does not find one beyond the last entry.

### Channel definitions

Each `FileChannelDefinition` gives a channel, counted from 0; a
`FileChannelKind`; and a `FileChannelAssociation` with the whole image, a colour
counted from 1 in the order of Table I.18 (PDF page 177), or nothing. A channel
may have several, as when one component is the red, the green and the blue. They
are written in the order given.

The writer applies these rules of I.5.3.6 (PDF pages 176 to 178):

- Every channel and every colour has a definition. The colours are those of the
  colour specification, and no definition is associated with another.
- There are none where the channels are the colours in their order. A
  definition of unspecified kind beside them changes nothing.
- Opacity comes from unsigned components. The writer takes this of the
  component and, where a palette comes between, of the column too.
- A colour has one opacity channel at most, straight or premultiplied. Opacity
  of the whole image counts as that of each colour.
- In a JP2 file, two channels have the same kind and association only where both
  have neither.
- A codestream with a component transform has red, green and blue as channels 0,
  1 and 2, which are its components 0, 1 and 2 without a palette between.

Part 15 D.6 (PDF pages 63 and 64) changes four things in a JPH file:

- there is at most one definition of opacity, and it is of the whole image;
- several channels may have the same kind and association, such as two greens;
- `FileChannelKind::ApplicationDefined` is a colour whose meaning, and whose
  association with any value, is the application's; and
- without a colour specification no channel is a colour (D.2, PDF page 62).

The writer is stricter than the text in two places. It refuses a definition
that repeats another, which would say nothing, and, in a file of unspecified
colour, one associated with a colour, unless it is application-defined.

This project's reader takes the boxes of every file that these rules admit.
Whether it decodes the codestream inside is a matter of the [decoder's own
limits](general-part1-decode.md), such as the bound on the packet state of a
tile. It also takes definitions that the writer refuses: the two above, a
channel of unspecified kind associated with a colour that the file's colour
does not have, opacity from an unsigned palette column that a signed component
indexes, and, beside a codestream with a component transform, channels 0, 1 and
2 that are other than red, green and blue or other than components 0, 1 and 2.
It undoes the transform of those components and gives the samples to the
channels that the file defines.

It [renders](jp2-presentation.md#general-presentation) fewer than it takes: not
opacity that differs between colours or belongs to none, premultiplied opacity
with sYCC, ICC or code point colour, some
[code points](colour-code-points.md#code-points), palette columns over 32 bits, two channels of one
colour or an application's colour. It returns the components of those, and
leaves channels of unspecified kind out of what it renders.

### Resolution

`with_resolution` takes a `ResolutionInfo`, the type that inspection reports,
with a capture resolution, a default display resolution or both. Each is a
`GridResolution` of reference grid points per metre: in each direction a
numerator and denominator of 1 to 65535, and a power of ten of -128 to 127
(I.5.3.7.1 and I.5.3.7.2, PDF pages 178 to 181). 300 dots per inch is 30000 /
254 x 10^2. The writer writes the numbers as given and reduces nothing.

## Metadata

`with_metadata` takes a list of `FileMetadata`, each of which becomes one box at
the top level of the file, between the JP2 header and the codestream, in the
order given. The text lets these boxes come anywhere after the file type box
and gives their order no meaning (I.2.2, PDF page 161). Before the codestream, a
reader has them without passing over it.

| `FileMetadata` | Box | Contents |
|---|---|---|
| `Xml` | XML (I.7.1, PDF page 181) | The bytes given, which should be a well-formed XML document. |
| `Uuid` | UUID (I.7.2, PDF page 182) | The UUID, then the bytes given. |
| `UuidInfo` | UUID Info (I.7.3, PDF pages 182 and 183) | A UUID List box of up to 65535 UUIDs, then a Data Entry URL box of version and flags zero with the URL. |
| `IntellectualProperty` | Intellectual Property (I.6, PDF page 181) | The bytes given. The text reserves their format. |

A payload is written as given. The writer does not parse XML, compare UUIDs, or
resolve URLs, and does not say that any is valid. A URL must be ASCII and hold no
NUL, which ends it in the box. One with other characters is for the caller to
percent-encode. It may be relative, or empty. A file has at most 65536 of these
boxes, with at most 256 MiB of contents together, which are this project's
bounds and not the text's.

The text does not let a file need its XML to be decoded, and nothing here
checks that of a payload.

### Reading metadata

`read_file_metadata` returns these boxes of any JP2 or JPH file, in file order,
as the same `FileMetadata`, borrowed from the file. `FileMetadataBox::place`
says whether a box is at the top level or in the JP2 Header box. It finds boxes
after the codestream too, but not in the superboxes of ISO/IEC 15444-2.

`read_source_file_metadata` reads the same boxes through a positioned source,
and passes over the contents of every other box but those of the signature, File
Type and JP2 Header boxes. Its result owns the contents, and gives the same
`FileMetadataBox` values. It reads each box header before it judges any box, so
a file with two faults may be refused for the other one.

`FileMetadataLimits` bounds the number of boxes and the bytes of their contents.
Over a positioned source it also counts the boxes that are passed over, the
compatible brands of the File Type box, and the bytes of the three boxes that
are read.
The defaults are the writer's own bounds. Past either, the reading is
`J2kError::LimitExceeded` before more is stored.

A reading returns every such box or an error. The file's boxes must be as
inspection requires. The reading also refuses a metadata box before the file
type box, a UUID box shorter than its UUID, and a UUID Info box that is in the
JP2 header or does not hold one whole UUID List box and then one whole Data
Entry URL box. It passes over boxes that it does not know (I.8, PDF page 184),
and does not compare `IPR` with the boxes found. Decoding and inspection take a
file with malformed metadata, as before: its image does not depend on it.

`inspect` still lists the metadata boxes of a file in `Metadata::records`,
where XML and UUID boxes have kinds of their own and the other two are unknown
boxes with a label.

### Reading ICC profiles

`read_file_icc_profiles` returns the ICC profile of each Colour Specification box
in the JP2 Header box of a JP2 or JPH file, in file order and borrowed from the
file. `FileIccProfile::specification` is the number of the box among the Colour
Specification boxes, from 0, counting those without a profile, and `restricted`
says which of the two methods it has. `profile` is every byte of the box after its
three fields. The first specification governs a file's colour, as
`inspect_file_color` tells it, and the others are given too.

A file without a profile gives an empty list. The profile is not parsed, so one
that is damaged, or that no rendering takes, is given as the file has it. Damaged
boxes are the errors that inspection gives, and a raw codestream, or a JPX file that
is not a JP2 file too, is `J2kError::Unsupported`.

`read_source_file_icc_profiles` does the same through a positioned source, and
passes over the codestream and every box but the signature, File Type and JP2 Header
boxes. Its result owns the bytes, and its `profiles` borrows them.

`FileMetadataLimits` bounds both, and past it they fail with
`J2kError::LimitExceeded`. In memory it counts the boxes that hold a profile, and the
bytes of their contents. Over a source it counts what `read_source_file_metadata`
counts, and the bytes are those of the three boxes that are read.

## What is refused

A contradiction is `J2kError::InvalidParameter`, whose `parameter` is the
option at fault:

| `parameter` | Refused |
|---|---|
| `format` | An HTJ2K codestream in a JP2 file, and any other in a JPH file (Table A.10, PDF page 43; Part 15 D.5, PDF page 63). One component with high-throughput code-blocks makes a codestream HTJ2K. |
| `header` | A `FileImageHeader` given with `with_header` whose size, component count, precision or sign differs from the codestream's. The writer needs no header; this is for a caller that has one to check. |
| `color` | More colours than channels, without channel definitions; a signed channel for a colour; a component transform with colour that is not red, green and blue (I.5.3.6, PDF page 176); a profile that its method does not admit; and a method, or no colour specification, that the format does not admit. |
| `palette` | Columns, entries or values outside the limits above; a mapping of no channels or more than 65536, or that names a component or column that is not there; and a palette between a component transform and its colours. |
| `channels` | More channels than colours, without channel definitions; more than 65535 definitions; and definitions that break a rule above. |
| `resolution` | Neither a capture nor a default display resolution, and a numerator or denominator of zero. |
| `metadata` | More boxes, contents or UUIDs than the bounds above, and a URL that is not ASCII or holds a NUL. |

Table I.10 (PDF page 173) gives the enumerated colour spaces unsigned values
only, and advises against a component transform with sYCC. I.5.3.6 goes further
and has the image be RGB where the codestream uses one, which is the rule that
the writer applies. I.5.3.3 (PDF page 171) discourages signed samples with an
ICC profile and says that ICC does not define them, so the writer refuses those
as well.

Channels that are not colours may be signed, except those of opacity, and so may
components that index a palette.

Metadata boxes in another place, more than one colour specification, and a
colour specification beside an image header that says the colour is unknown are
not offered. Neither is a codestream whose Rsiz or CAP asks for more than Parts 1 and 15, which is
`J2kError::Unsupported`.

`wrap_codestream` parses the codestream's marker segments, as inspection does,
and refuses one that is malformed or whose packets contradict its own Part 15
signalling. That last check, of the packets, stops at a budget that grows with
the codestream's length, as inspection's does
([general decoding](general-part1-decode.md)). A contradiction in a tile past it
may go unreported, but only where headers declare far more code-blocks than the
codestream has bytes. Builds without the `std` feature do not make the check. The codestream must be complete, to its EOC marker, and nothing may
follow that. A last tile-part whose `Psot` is zero is complete if the codestream
ends with the marker (A.4.2, PDF page 39). Packet and code-block data is not
decoded, so damage there passes into the file. `encode_general_file` checks the
options against the image before it encodes, and checks the header against the
codestream it wrote. `max_output_bytes` counts the codestream alone.

## Evidence

`crates/emuella-j2k-test-support/tests/file_writing.rs` compares whole headers
with bytes worked by hand from the clauses above, for each format, colour
method and mixture of depths; reads the files back as components and as
rendered colour; and checks every refusal, each truncation of a codestream, and
damage to each byte of a codestream and of a profile. The profiles are
synthetic. `file_writing/channels.rs` beside it does the same for palettes,
channel definitions, resolutions and files of unspecified colour. It also tries
every choice of up to three definitions of two channels, and of opacity beside
three colours, on the writer and the reader, whose rules are separate code: the
reader takes all that the writer does, and refuses all that the writer does but
for the strictnesses above, of which those of a signed index and of a component
transform have tests of their own. `file_writing/metadata.rs` compares the
metadata boxes with bytes worked by hand, reads them back, checks that decoding
and inspection are as without them, and reads malformed boxes, every truncation
of a file and damage to each of its bytes.
One file with an ICC profile is read back with and without [black-point
compensation](jp2-presentation.md#black-point-compensation). The 64-bit box
length is checked with a small limit in its place, since the box that needs it
is over 4 GiB.

The `file_write_round_trip` fuzz target of the codestream fuzz workspace writes
a small image with options of its input's choosing, which reach every box above.
It compares the file with a second account of the boxes written for the target,
reads the samples, resolution and metadata back, and then reads the file again
with two bytes damaged. `container_parser` reads the metadata of arbitrary
bytes.

As a check from outside, not kept in the repository, OpenJPEG 2.5.4 and FFmpeg
9.0.2 read 36 files of 96 by 80 samples written by `encode_general_file`:
greyscale and three components at 8, 12 and 16 bits, in both formats, with
every colour that the format and components admit. FFmpeg returned the samples
given for all 36, which at 12 bits it scales by 16. OpenJPEG did for the 30
that are not sYCC, and turned those into RGB. That says that the boxes lead
both to the codestream and its shape. It does not check what either makes of a
profile, and nothing outside this project has checked the refusals.

Files of several quality layers read as their codestreams do. In one run 1477
JP2 files of several layers read exactly as their raw codestreams did in
OpenJPEG and FFmpeg. In another so did 1267 JP2 files and 1514 JPH files, with
layers by coding passes, of target sizes and of target qualities: the same
samples, or a refusal of both. What the two make of the codestreams, and that
neither reads several HT sets in a code-block, is in
[general encoding](general-encode.md#quality-layers-raw-and-in-files).

The same two programs read 26 files of 96 by 80 samples with the boxes above,
13 in each format: opacity, straight and premultiplied, at 8 and 12 bits;
reordered channels; palettes of 8 and 12 bits; and resolution. OpenJPEG returned
the expected samples of 22, with palettes applied and channels put in the order
of their colours. It refused the other four, whose palettes have more columns or
fewer than the file has channels, which the text allows. FFmpeg returned the
expected samples of 14 and took the shape of a pixel from the capture
resolution. It differed on the rest: opacity in the first channel, 12-bit
palettes, a 4-bit index, and palettes with other than three columns and
channels. A file for other programs is therefore safest with one palette column
for each channel. How either treats premultiplied opacity was not checked.

Both sets were read again, 62 files, with an XML, a UUID, a UUID Info and an
Intellectual Property box added to each. Both programs did with every file what
they do without the boxes. That says that the boxes are passed over cleanly. It
does not check their contents, which are written from the text and checked by
this project alone.
