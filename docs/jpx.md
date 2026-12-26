# JPX files

`read_jpx` reads the structure of a JPX file: its codestreams, the headers that
describe them and the compositing layers, its reader requirements and its
metadata. `read_jpx_codestream` gives the bytes of any one codestream, for the
entry points that take a raw codestream. `decode_jpx_layer` renders one
compositing layer. `compose_jpx` composes and animates the layers by the
Composition box, one picture at a time, and `compose_jpx_thread` goes on with
the instructions of Compositing Layer Extensions boxes. `write_jpx`
[writes a file](#writing-a-file) with any of this.

Clauses that name no part are of ISO/IEC 15444-2:2023 (Rec. ITU-T T.801),
the edition identified by the text at retrieval revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`, catalogued as 2021. Those that name
Part 1 are of ISO/IEC 15444-1:2024, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. Pages are PDF pages.

## Every box that is read

| Box | Text | What is read | What is not checked |
|---|---|---|---|
| `jP  ` | Part 1 I.5.1, page 166 | Must be first, with its fixed contents | |
| `ftyp` | M.8, page 175 | Must be second and list `jpx `. The brand, the minor version and the list | |
| `rreq` | M.11.1, pages 182 to 185 | Exactly one. Both masks, and each feature with its mask | Features other than 13 and 14 are not compared with the file. Nor is a baseline's list |
| `jp2h` | M.5.2.1, page 165; M.11.5, page 188 | At most one, anywhere at the top level. Its boxes are defaults, and `ihdr` is first when there is one | In a baseline, whether there is one |
| `dtbl` | M.11.2, page 186 | At most one. The URLs | Whether anything uses a URL |
| `ftbl`, `flst` | M.11.3, pages 186 and 187 | A codestream in fragments. Each fragment, which is whole in this file unless it names another. Exactly one `flst` box, which other boxes can be beside | Whether a fragment is in a `bfil` box, which the text forbids |
| `cref` | M.5.2.2, page 165; M.11.4, pages 187 and 188 | The box that it stands for, as if that were in its place. It may be in pieces | |
| `jpch` | M.11.6, pages 190 and 191 | None, or one for each codestream, in the codestreams' order, with those that `jclx` boxes repeat | Whether its `ihdr` box says that there is a `jp2i` box |
| `jplh` | M.11.7, pages 191 and 192 | A header for each compositing layer, in order | |
| `ihdr`, `bpcc` | M.11.5.1 and M.11.5.2, pages 188 to 190; Part 1 I.5.3.2 | Size, components, depths and compression type | Whether the depths are those of the codestream |
| `pclr`, `cmap` | Part 1 I.5.3.4 and I.5.3.5 | The palette, and what each channel is made from | |
| `cgrp`, `colr` | M.11.7.1 to M.11.7.3, pages 192 to 199 | Every specification, by any of the five methods | What an ICC profile, a vendor's method or an enumerated colourspace holds. Whether Rec. ITU-T H.273 lists the code points of a parameterised one, until the layer is rendered. Whether a `cgrp` box has a `colr` box of a method that is read |
| `cdef` | M.11.7.5, pages 202 and 203 | The kind and association of each channel | Whether the channels exist, until the layer is rendered |
| `opct` | M.11.7.6, pages 203 and 204 | The kind of opacity, and the key colour | Whether the key fits the channels, until the layer is rendered |
| `creg` | M.11.7.7, pages 204 to 206 | The codestreams of a layer, and where each lies on the layer's grid | |
| `res `, `resc`, `resd` | Part 1 I.5.3.7 | As in a JP2 file, but other boxes can be beside `resc` and `resd` | |
| `pxfm` | M.11.7.8, pages 206 and 207 | What the bits of each channel stand for | Whether each channel is there once. Rendering asks for each channel that it uses |
| `comp`, `copt`, `inst` | M.11.10, pages 208 to 212 | At most one `comp` box, at the top level. The size of the picture, the repetitions, and every instruction. `copt` is first and there is one, and there is an `inst` box at least | Whether there is a layer for each instruction |
| `jclx`, `jlxi` | M.11.21 and M.11.22, pages 222 to 225 | Every one. A `comp`, `jpch` and `jplh` box are before the first, and none after it. `jlxi` is first in the box, then its `jpch` boxes, and then its groups, each of `jplh` boxes with the `inst` boxes after them. The counts of `jlxi` are those of the boxes | The number of pictures, until the thread is composed |
| `j2cx`, `j2ci` | M.11.23 and M.11.24, pages 225 to 227 | The codestreams inside, after all of the top level, and before any `mdat` or `free` box in the same `j2cx` | The advised length in `j2ci` |
| `asoc`, `grp ` | M.11.11, pages 212 to 214; M.11.25, page 227 | The boxes inside, with their parent | |
| `nlst` | M.11.12, page 214 | Each number, as a codestream, a layer or the rendered result. Only in `asoc` and `grp ` | Whether the codestream or layer exists |
| `lbl ` | M.11.13, page 215 | UTF-8 text without the characters that the text excludes | |
| `uuid`, `bfil` | Part 1 I.7.2; M.11.14, pages 215 and 216 | The UUID, and the rest as bytes | |
| `xml `, `uinf`, `jp2i`, `roid`, `chck`, `mp7b`, `drep`, `dxml`, `hxml` | M.11.15 to M.11.19, pages 216 to 222; M.11.26 and M.11.27, pages 227 and 228; Part 1 I.6 and I.7 | The bytes | Their contents |
| `mdat`, `free` | M.11.9 and M.11.20, pages 208 and 222 | Skipped. Fragments point into `mdat` | |

Metadata is listed wherever it lies: at the top level, inside any superbox of
the table, and inside associations and groups to a depth of 32. The exceptions
are `comp` boxes, whose instructions alone are read, and `drep` and `uinf` boxes,
whose contents are not read at all.
`JpxMetadataBox::place` and `parent` say where that is. A box in a `cgrp` or
`res ` box is of the header that this is in.

A box of another type is skipped in all of these places, as M.12 asks (page
228), and so is a `free` box (M.11.20). One of the types above in a place that
the text does not give it is an error. So is anything beside the `flst` box of a
`cref` box or the `url ` boxes of a `dtbl` box, which are not superboxes.

## Codestreams, layers and defaults

Codestreams are numbered from 0 in the order of the file, whether they are in
`jp2c` or `ftbl` boxes (M.5.1.3, page 164). Without `creg` boxes, layer *n* is
codestream *n*. With one, every `jplh` box has one and is a layer (M.5.1.1).

`JpxFile` holds the headers as they are in the file. Its methods, such as
`image_header`, `component_format`, `palette`, `color_specifications` and
`layer_codestreams`, give what applies to one codestream or layer once the
defaults are taken into account. The default `bpcc` box goes with the default
`ihdr` box, so it does not apply to a codestream with an `ihdr` box of its own
(M.11.5.1, page 189). An `opct` box puts the default `cdef` box aside
(M.11.7, page 192).

### Layer extensions

A `jclx` box has headers of further codestreams and layers, and states how many
times all of them are repeated (M.11.21, pages 222 to 225). A few bytes can state
billions of layers, so nothing is made for each. `JpxFile::extensions` has each
box as it is in the file, with its repetitions and the numbers of its first
codestream and layer, and the methods work out the rest:

- `layer_count` counts every layer, and `layers` those of the top level, which
  are the first ones;
- the methods that take the number of a codestream or a layer, and
  `decode_jpx_layer`, take those of the extensions too; and
- `layer_codestreams` gives the codestreams of that repetition. `registration`
  gives the `creg` box, with its numbers as they are in the file.

The last box can leave its repetitions to the number of codestreams in the file.
They must then fill a whole number of repetitions.

Metadata in a `jclx` box is listed once. In a `jpch` or `jplh` box there it is
repeated with that header, and `JpxMetadataBox::place` names the header. Anywhere
else in the box it stands for every repetition. The numbers of an `nlst` box in
either place follow the repetition: `JpxFile::entities` gives them for one.

## Decoding a codestream

`read_jpx_codestream` borrows the codestream, or joins its fragments. Decode the
bytes with `decode` in component mode or any other entry point for raw
codestreams. This serves codestreams with the
[Part 2 extensions](part2-signalling.md) that the decoder admits, which JP2 and
JPH files may not hold. The samples are the codestream's components. The
palette, channels, colour and registration that the file gives are not applied.

The codestream must have the width and height of its `ihdr` box, and its number
of components when it uses no Part 2 extension.

## Rendering a compositing layer

`decode_jpx_layer` renders one layer by itself. It gives no place on a page, no
time and no other layer: [the composition](#composing-the-layers) has those.

- **Channels.** The channels of the layer are those of its codestreams, one
  after another, in the order of the `creg` box (M.5.1.2, page 164). In each,
  a `cmap` box gives them, with columns of the codestream's own palette, or
  they are its components. The `cdef`, `opct` and `pxfm` boxes speak of channels
  by these numbers.
- **Registration.** The `creg` box places the reference grid of each codestream
  on the grid of the layer (M.11.7.7, pages 204 to 206), in fractional points.
  The size of the layer is the area that all its codestreams cover, grown out to
  whole points. Each point of the layer shows the nearest point of a codestream's
  grid, or the earlier of two that are as near, and the sample that a component
  has or holds there. The text gives the geometry and no filter, so taking the
  nearest point is a choice of this decoder.
- **Numbers.** Samples are signed or unsigned integers, or what the `pxfm` box
  says: fixed-point numbers, floating-point numbers of any division into
  exponent and mantissa, or a mantissa in one channel with an exponent in another
  (M.11.7.8, pages 206 and 207). The nominal maximum of each (Table M.24bis, page
  195) is the full intensity of its colour.
- **Colour.** The table below. Of the colour specifications that apply to the
  layer, the one of highest precedence that can be rendered with the layer's
  channels and opacity is used, and the first of these when several have it. When
  none can be, the refusal is that of the first choice. A specification that the
  channels contradict, such as one with a colour that no channel has, is an
  error, and is not passed over for the next.
- **Opacity.** One channel for the whole image, or one shared by every colour,
  straight or premultiplied, from a `cdef` or `opct` box. A chroma key becomes an
  opacity plane of 0 and the greatest value.

| Colourspace | Rendered as |
|---|---|
| Greyscale (17), sRGB (16) | `Grayscale` or `Rgb`, with the samples as they are |
| Bi-level (0 and 15) | `Grayscale` of one bit, with white as 1 |
| sYCC (18) | `Rgb`, as [JP2 files](jp2-presentation.md) are. Signed chroma samples are about 0 |
| CMYK (12) | `Cmyk`: a label for the ink coverages of the file, with no conversion to RGB |
| CIELab (14) with its parameters, for illuminant D50 | `Rgb`, by Equation M-18 (page 199), then as [ICC colour of D50](jp2-presentation.md#any-icc-profile) is converted to sRGB |
| A restricted ICC profile | `Grayscale` or `Rgb`, as in JP2 files |
| Any other ICC profile, when `DecodeOptions::any_icc_profile` is set | `Rgb`, as in JP2 files |
| [Code points](#parameterised-colour) of Rec. ITU-T H.273 | `Rgb`, converted to sRGB |

With an opacity, the result is `Rgba` or `RgbaPremultiplied`, and grey is
repeated into red, green and blue.

Unsigned integers that need no conversion are given exactly, each channel at its
own precision. When a colour channel is converted, or is signed, fixed-point or
floating-point, all of them take the finest precision among them, where a number
that is not an integer counts for 16 bits. CIELab and any-ICC colour have 8 bits
at least. Numbers that are not integers are clipped to the nominal range before
the conversion, and results are clipped to that of the image.

What `decode` renders of a JP2 file, a layer with the same boxes and one colour
specification gives alike.

### Parameterised colour

A `colr` box of the parameterised method has four code points of Rec. ITU-T H.273 |
ISO/IEC 23091-2 (M.11.7.3.4, pages 198 and 199). `JpxColorMethod::Parameterized`
gives them as the file has them. A layer is rendered by them as `Rgb`, with the
colours in sRGB, or refused by the value that cannot be. [Colour code
points](colour-code-points.md) lists every value, the conversion and the readings.

Such a specification takes its place among the others of the layer by its
precedence. A file that has one of higher precedence beside, say, an enumerated
colourspace is therefore rendered by the code points when they can be, and by the
other when they cannot.

## Composing the layers

`compose_jpx` gives the pictures that the layers make by the instructions of the
Composition box, as an iterator. Each picture is rendered when it is asked for,
and comes with the milliseconds that it is shown for, or `None` to wait for the
user. `JpxFile::composition` has the instructions as they are in the file.

A picture has the width and height of the `copt` box, in red, green, blue and
opacity that is not premultiplied. It begins transparent. Its samples have 8
bits, or 16 when the file states a component or a palette column of more than 8.

- **Layers.** Each instruction has the next layer that has not been used, or the
  one that an earlier NEXT-USE kept for it. The pictures end with the
  instructions, or at one that has no layer (M.5.3, page 166).
- **Place.** The layer, rendered as above, is cropped, then turned, then flipped,
  then scaled, and its top left corner is put at the offset (page 212). What is
  outside the picture is left out.
- **Opacity.** It is drawn over what is there by Equation M-1 (page 166). Its
  samples are first scaled to those of the picture, and the result is rounded to
  the nearest value after each layer.
- **Time.** An instruction is shown for LIFE times TICK. One of no life is drawn
  together with the next (M.5.3.2.1, page 167), and one that does not persist
  either is not drawn. After a picture that does not persist, the next begins
  from what was there before it.
- **Repetition.** An `inst` box is repeated in place, without end if it says so.
  `JpxComposition::repeats` says how many times to play the whole again. Each
  time begins from a transparent picture and the first layer (M.5.3.2.3), and so
  is the same as the first. This is left to the caller: call `compose_jpx` again.
- **Pausing.** `JpxFrames` borrows the file. `JpxFrames::pause` gives what it has
  come to without the file, to keep where a borrow cannot be, and
  `JpxPausedFrames::resume` goes on with the same file, read again. One that
  differs in the size or depth of its pictures, or in the number of its
  codestreams or of the extensions that have instructions, is refused. One that
  differs otherwise gives pictures of its own within the same limits.

This is the primary presentation. The layers of the extensions, and their
instructions, are not part of it.

### Presentation threads

Each group of a `jclx` box that has instructions makes a presentation thread
(M.11.21, page 224). `JpxFile::presentation_threads` says how many a file has: the
most that any of its boxes makes. `compose_jpx_thread` gives the pictures of one,
from 1 up, and those of `compose_jpx` for thread 0. A thread is

- the pictures of the Composition box; and then
- for each `jclx` box with instructions, those of the group of the thread's
  number, or of the last one with instructions when the box has fewer.

The instructions of a group have only the layers of that group: those of the
first repetition, then those of the second, and so on.

- **Background.** Each group starts from what the Composition box leaves once all
  of its instructions are done. What a group draws is not there for the next box.
- **Time.** The first picture of a group starts at the time that the box states,
  counted from the first picture of the Composition box. `JpxFrame::start` has
  the start of every picture. A picture stays until the next one starts, which
  after the last of a box can be later than its `duration` says.
- **Shortening.** No picture is there once the box after it starts, or any later
  one. One that would last longer is made shorter, and one that waits for the
  user does so until then. One that would start then or later is left out. Those
  that are left out of the Composition box are still part of the background.
- **Depth.** The samples of a thread have 16 bits when a header in any `jclx` box
  states more than 8, too.
  In the primary presentation, of these headers only those of codestreams that a
  layer of the top level uses count.
- **Repetition.** `JpxComposition::repeats` counts for the thread as a whole.

## Writing a file

`write_jpx` writes the file that a `JpxContents` describes, and `write_jpx_into`
writes it in a buffer. The description has the types that `read_jpx` gives, each
with a `new` and the parts that `with_` methods add. The code is `jpx::write` in
the container crate, which writes the boxes, and in the core crate, which finds
what the boxes have to say and checks it.

`JpxContents::new` takes codestreams and a colour, and each codestream is then a
layer. A codestream comes from the [general encoder](general-encode.md) or from
anywhere else, and its bytes are kept. Everything else is optional: palettes and
component mappings, layer headers, a composition, layer extensions, codestreams
in pieces or in groups, and metadata in any box that can have some.

### What the file is

The boxes have one order: `jP  `, `ftyp`, `rreq`, `jp2h`, `jpch`, `jplh`, `comp`,
`jclx`, the metadata of the top level, `jp2c` or `ftbl` for each codestream,
`j2cx`, and an `mdat` box with the pieces of the codestreams that are in some. In
a header, the labels come first, then the boxes that describe it, and then its
other metadata. In a `jclx` box, metadata comes after the last group.

These are filled in:

- the `ihdr` and `bpcc` boxes. The JP2 Header box has those of the first
  codestream unless the caller gives others, and a codestream that they do not
  describe has its own in its `jpch` box. The depths are those of the decoded
  components, after a point transform (M.11.5.1, pages 189 and 190). The flag for
  intellectual property says whether there is a `jp2i` box for the codestream
  (M.11.5.1, page 189);
- the counts of the `jlxi` boxes, and those of the `j2ci` boxes, with the common
  length that these advise when there is one (M.11.24, pages 226 and 227); and
- the `rreq` box.

An instruction set has only the parameters that one of its instructions has
otherwise than by default (Table M.38, page 210).

### Reader requirements

The features (Table M.14, pages 183 to 185) are found from the contents:

| Feature | When it is listed |
|---|---|
| 2 | There is more than one layer |
| 4, 5 | A codestream is of Profile 1; or of neither Profile 0 nor Profile 1 |
| 6, 72, 84 | A codestream uses Part 2, other than for a nonlinear point transformation or the lengths of precincts, which a reader can pass over; for those alone; with extended block coding, such as another start of the arithmetic coding bypass |
| 86 | A codestream has high-throughput code-blocks |
| 9, 10, 11 | A layer has opacity, premultiplied opacity or a chroma key |
| 13, 14 | A codestream is in pieces, in order or out of order |
| 17, 23 | There is a composition of several layers; and they have no colour in common |
| 21, 32 | A layer has several codestreams; or one that is not at the scale of its grid |
| 25, 26 | The composition has times; and its first instruction does not cover the picture |
| 28, 30, 33 | An instruction uses a layer again, does not persist, or scales a layer |
| 34, 35, 41, 39, 40 | There is a `roid`, a `jp2i`, or a `drep` box; or a `chck` box with a signature or with a digest |
| 44, 47 to 61, 71, 73, 74, 83, 85 | A colour that JP2 does not have |
| 62 | The two directions of a resolution differ |
| 80, 81, 82 | A channel is of fixed point, floating point, or a mantissa or an exponent |

`JpxContents::stated_features` adds 36, 37, 38 and 67, which say what metadata is
about, and `vendor_features` those of vendors. A colour that a vendor defines
needs one of these.

Each feature has a column in the masks. Understanding the whole file needs all of
them, and displaying it those that any of its layers or pictures needs. When a
layer has several colours, any one of them is enough to display it, and they
share one more column. That is left out when one of them is a colour that every
reader of JP2 files knows. Metadata is not needed for display, nor is a codestream
that no layer is of. A composition of more than 1,048,576 instructions is listed
with feature 33 without a search for one that scales.

### The baseline

With `JpxContents::baseline`, the `ftyp` box lists `jpxb`, or `jhxb` when the
first codestream is an HTONLY one, and the file is refused unless a reader of that
baseline can display its first layer (M.9.2, pages 175 to 177). Two things that
the text allows are refused: a codestream with the irreversible array-based
decorrelation, and a first `jpch` or `jplh` box with anything but opacity, a
registration and metadata, though the `jp2h` box has nothing of that kind. That
layer has no chroma key, and no pixel format but that of integers. The baseline
names neither, and nothing outside it may change what its reader shows (M.9.2.9).

### What is not written

A description is refused if the file would break a rule of the text. The file is
read again before it is returned, so everything that `read_jpx` refuses and every
[departure](#departures) is refused here. What is read is compared with the
description: headers, instructions, the contents and place of all metadata, and
the bytes of each codestream. These are checked too:

- each codestream is one whole codestream that `inspect` can describe. An `ihdr`,
  `bpcc` or `cmap` box that a caller gives must fit it;
- each layer has a colour, of a method and with parameters that the text lists,
  and an ICC profile is one that [JP2 or JPH files](file-writing.md) can have by
  that method. Its channels exist, have a colour of that colourspace and are of
  one format each, opacity is unsigned, and a bi-level colour has unsigned samples
  of one bit. Whatever the colour is, a chroma key has a value for each channel
  that its precision holds, a fraction or a mantissa fits in its samples, and a
  channel of mantissas has one of exponents;
- there is a codestream at the top level for each layer that no `jclx` box has. In
  a file with registrations, those that its `jplh` boxes at the top level name are
  there (M.11.23, page 225);
- all codestreams of a registration have the scale and the place that the text
  allows, and every codestream header and layer header is for something;
- an instruction has a layer to use, and times come with a tick;
- a number in an `nlst` box is that of a codestream or a layer. In a second
  `jclx` box, it is not one of those that the text gives two meanings;
- metadata is where the text allows it, `lbl ` and `nlst` boxes have what they
  describe beside them, and `dxml` and `hxml` boxes are in an association with
  XML; and
- a `chck` box has a digest or signature of the length that its type has. One of
  a range of bytes is of whole boxes, from one that is beside it to the end of
  another there or of the file (M.11.17, pages 220 and 221). Offsets are those of
  the finished file, so write it twice, and find the boxes in the first. At the top
  level, give the signature a range of 0 and 0 at first. In another box that range
  is refused, since nothing beside the signature begins at 0. At first, put an
  `xml ` box of the same length there, and add a `chck` box with a range of 0 and 0
  as the last metadata of the top level. The Reader Requirements box, which says
  that there is a signature, then has its final length, and the boxes beside the
  signature are where they will be without the added one. The codestreams are not:
  in that first file they come later by the length of the added box, so allow for
  it in a range that covers one. A codestream in pieces has a `ftbl` box, which
  comes later as well, and the offsets that it states are those of the pieces in
  each file, so compute a digest that covers one from the finished file. No digest
  is computed or compared, here or in reading.

An error names the field of `JpxContents`, or the rule. `cref` and `dtbl` boxes
are never written, nor pieces in other files, codestreams of another compression
type, or a last `jclx` box that does not say how often it is repeated. Two layers
that one instruction would have to use again are `J2kError::Unsupported`.

These are the caller's word: what is in a metadata box other than `lbl `, `nlst`
and the ones named above, how many pictures the threads of a `jclx` box have, that
a crop is within its layer, and the code points of a parameterised colour, which
are written as they are.

## Departures

Some files break a rule of Annex M in a way that leaves their structure clear.
`read_jpx` describes such a file, and `JpxFile::departures` lists each rule that
it breaks, once, with the position of the first box that does.

`read_jpx_codestream`, `decode_jpx_layer`, `compose_jpx` and
`compose_jpx_thread` give the samples of a file that breaks rules when all of the
breaks leave every picture certain. The samples are those of the same file without
the breaks. These functions take the `JpxFile` that lists the rules, and do not
say again that one is broken, so look at `JpxFile::departures` before using the
samples. A break that leaves a picture in doubt sets `JpxDeparture::doubt` to the
position of the first box that does so. The functions then refuse the whole file
by the name of the rule.

| `JpxRule` | Text | The rule | What a break leaves of the pictures |
|---|---|---|---|
| `MinorVersion` | M.8, page 175; Part 1 I.5.2, page 167 | The minor version is 1 when the brand is `jpx ` | Certain. A reader goes on whatever the minor version is, and no box has another meaning for another version |
| `RequirementsAfterFileType` | M.11.1, page 182 | `rreq` follows `ftyp` immediately | Certain. There is still exactly one `rreq` box. It says what a reader needs, and nothing in it depends on where it is |
| `FragmentsListed` | M.11.1, pages 182 to 185 | `rreq` lists feature 13 or 14 for codestreams in fragments that are in order or out of order in this file | Certain. The `flst` box gives the place, length and order of every fragment (M.11.3.1, pages 186 and 187). The feature only announces it |
| `BaselineFragmentOrder` | M.9.2.5, page 177 | In a file that lists `jpxb`, or `jhxb`, whose rules are the same (M.9.2, page 175), the first layer's fragments are in this file and in order | Certain. The rule limits what a baseline reader has to do. The `flst` box still gives the order. A fragment in another file is refused as one |
| `BaselineHeaderPosition` | M.9.2.7, page 177 | In such a file, `jp2h` is before the first `jp2c`, `ftbl`, `mdat`, `jpch` and `jplh` box | Certain. In any other file it can be anywhere at the top level, and its boxes are defaults for the whole file wherever it is (M.5.2.1, page 165; M.11.5, page 188) |
| `CrossReferencePlace` | M.11.4, pages 187 and 188 | `cref` is only in `jpch`, `jplh` and `asoc` boxes | It depends on the file. In a `cgrp` box, certain: that box is in a `jplh` box, and what a header refers to is as if it were stored in it (M.5.2.2, page 165). In a `comp` box, in doubt when it refers to a `copt` or `inst` box: nothing says that a composition by reference is one. Certain when it refers to anything else, which a `comp` box gives no meaning |
| `ExtensionMetadataPlace` | M.11.21, page 223 | In a `jclx` box, metadata is after the last group | Certain. Each group begins with a `jplh` box, and each but the last has an `inst` box, so the order of these alone says where a group ends. The counts of the `jlxi` box have to agree with it. Metadata has a place in the box, and changes no picture |

The judgement of each is from the clauses that it names. No rule is passed over in
silence, and `write_jpx` writes no file that breaks one.

The existing entry points for JP2 and JPH files do not look for departures. They
still decode a file of brand `jpx ` that also lists `jp2 `, as the JP2 file that
it says it is, when it breaks one of these rules. That stays, so that what they
give for a file does not change, and `read_jpx` says which rules it breaks. When
such a file lists `jph `, they refuse it as before, since a JPH file has that
brand itself.

The other rules of the baselines are not checked. An error of any other kind is
an error of the reading. A file that is damaged or cut short is one of those, and
gives no samples.

## Readings of doubtful text

| Text | Doubt | Reading |
|---|---|---|
| M.8, page 175 | The minor version is said to be 1 beside a rule on files whose brand is `jpx `, without saying whether it is for others too | It is for that brand. A file of another brand has the version that its own standard gives |
| M.5.1.1, page 164, and M.11.23, page 225 | Without `creg` boxes, each codestream is a layer. The other text wants a codestream at the top level for each layer that no `jclx` box describes | Without `creg` and `jclx` boxes, `layers` counts every codestream, those in `j2cx` boxes too. `jplh` boxes may not outnumber the codestreams of the top level. With a `jclx` box, each layer has a `jplh` box, and without `creg` boxes they may not outnumber the codestreams. Writing keeps the other text: without `creg` boxes there may not be more layers outside `jclx` boxes than codestreams at the top level |
| M.11.7.8, page 207 | A mantissa has the exponent of the same colour or of the whole image. A channel of no colour, or that no definition names, has neither | Such a channel of mantissas is written only with an exponent of the whole image |
| M.11.12, page 214 | It describes `nlst` as part of an association, and does not say that it is nowhere else | It is an error outside `asoc` and `grp ` boxes |
| M.11.7.2, page 195 | The values of APPROX that are legal are for files of brand `jpx ` | In a file of another brand, any value is read |
| M.11.7.2, pages 194 and 195 | Table M.22 lists the parameterised method, 5, and Table M.24 has methods 1 to 4 only | It is read, as M.11.7.3.4 defines its contents |
| M.11.7.1, pages 192 and 193 | It says which methods a layer can have once and which more than once, and does not name the parameterised one | Any number are read |
| Table M.28bis, page 199 | The last seven bits of the parameterised method are reserved, without a value | They are ignored |
| M.11.4, page 188 | A `cref` box in a `cgrp` box is not directly in one of the boxes that the rule names, but a `cgrp` box is itself in a `jplh` box | The strict one: it is a departure. The colour is still read, and used, since the `cref` box is in a `jplh` box all the same |
| M.11.4, page 188 | A `cref` box in a `comp` box is in a box that the rule does not name | It is a departure. What it refers to is still read, but a file that has a `copt` or `inst` box by reference there gives no samples |
| M.11.10 and M.11.10.2, pages 208 and 209 | The figure of the Composition box labels its instruction sets otherwise than the clause that states their type | `inst`, the stated type |
| M.11.4, page 188, and the note of M.11.25, page 227 | The note speaks of `cref` in a `grp ` box, which the rule does not name | It is read there without a departure, since a group's boxes are as if they were beside it |
| M.11.1, pages 182 to 185 | The list of features is accurate as far as the writer knows, and a note admits an empty one | A writer knows how it fragments a codestream, so a missing 13 or 14 is a departure. No other feature is compared |
| M.11.1, pages 182 to 185, and M.6, pages 168 to 174 | A feature mask can combine features in many ways, and the text asks for no one of them | A written file has one column for each feature, and one for each choice between colours |
| Table M.14, pages 183 to 185 | It has no feature for a parameterised colour, or for one that a vendor defines | Neither is listed. A vendor's colour needs a vendor feature, and a layer with a parameterised colour and others lists those of the others |
| Table M.14, page 183 | It names features for Profile 0 and Profile 1, and one for a codestream that is not restricted | Profile 0 is of every JP2 reader and is not listed. A codestream of any other profile of Part 1 is not restricted, as far as the table goes |
| M.11.5.1, page 189 | A `jp2i` box at the top level is not said to be of one codestream or another | It is of every one, and all `ihdr` boxes say that there is one |
| M.11.5.2, page 190, and Part 1 I.5.3.2, page 171 | Part 1 has no `bpcc` box for components that are all the same. Part 2 calls the box optional then | It is read, and must agree with the `ihdr` box |
| M.11.7.6, pages 203 and 204 | The conditions of Table M.34 are the reverse of the text and of Table M.33 | The text and Table M.33: the key colour is there for type 2 only |
| M.11.8 and M.11.23, pages 208 and 225 | One has `jp2c` at the top level only, and the other puts it in `j2cx` | It is read in both |
| M.11.17, page 221 | The OFF field is said to be absent when the source type is 1. Tables M.51 and M.52 have it, and LEN, for that type and not for 0 | The tables. Without the fields, nothing would state the range |
| M.11.17, page 221 | A range begins with a box at the same level as the signature, and has whole boxes only. The level could be a depth in the file or one superbox, and the end of the file is not the end of a box beside a signature that is in a superbox | In the same superbox, both for the first box and for the end. A range that ends with the file is accepted at any level, since every box is whole there |
| M.11.26 and M.11.27, pages 227 and 228 | The types of these two boxes are given as `dxml` and `hxml`, and as hexadecimal values that spell `xmld` and `xmlh`. Table M.13 repeats both | Either is read, and `JpxMetadataBox::box_type` says which it was |
| Table M.13, page 182 | It names the type of the Intellectual Property box as `ipr`, with the hexadecimal value of `jp2i` | `jp2i`, as Part 1 has it |
| M.11.21, page 224 | It counts repetitions, headers and layers from 1 in places, and codestreams and layers from 0 | All of them from 0, as M.11.6 and M.11.7 number the headers of the top level (pages 191 and 192) |
| M.11.21, pages 223 to 225 | The figure of the box names the types of some boxes otherwise than the clauses that define them | The types that those clauses and Table M.13 state |
| M.11.21, page 224, and M.11.4, page 188 | One admits a `cref` box directly in a `jclx` box, which the rule of the other does not name | It is read there without a departure, for metadata. The headers, the instructions and `jlxi` are themselves in the box |
| M.11.21, page 223 | Nothing is before the `jpch` boxes but `jlxi`. The groups follow those boxes, and `inst` boxes follow the `jplh` boxes of their group, immediately. No place is named for metadata, nor for a box between two `jplh` or two `inst` boxes of a group | Metadata is after the last group, and a `free` box anywhere, by M.11.20 (page 222). Metadata between the `jpch` boxes and the end of the last group is a departure. It is still read, and does not end a group, so the pictures are certain |
| M.11.21, page 224 | A `creg` box in a second `jclx` box is to name codestreams of the top level or of its own. The range that is stated for its own begins at the first of them. The mapping to a repetition takes numbers that begin after the top level | The two are the same when no box before it has `jpch` boxes. Otherwise a number of the top level is certain, and a layer with another that either admits is refused. A number that neither admits is an error |
| M.11.21, pages 224 and 225 | The numbers of an `nlst` box follow the same mapping, with no range stated | The mapping, for every number that is not of the top level |

No sample depends on the readings above, other than by a refusal. The samples of
a layer depend on these:

| Text | Doubt | Reading and evidence |
|---|---|---|
| M.11.7.7, page 205 | The area that a codestream covers can end at its last grid point, or half a step or one step beyond it | One step beyond. Codestreams without offsets whose sizes match by their scales, such as one of half the size at twice the distance, then cover the same area. With the first reading a scale of two would cost the layer its last column, and with the second a scale of four would |
| M.11.7.7, page 205 | The offset is to the centre of the first point of a reference grid. The point can be a place from which its sample is held to the next, or one about which its sample lies | About it, as a centre is. The nearest point is therefore shown, so that a codestream of half the size with an offset of half a point lies evenly over the other. For one of half the size without an offset, both readings show the same |
| M.11.7.7, page 205 | The image area of a codestream need not begin there, and the text does not say that it moves the area | A layer with a `creg` box and such a codestream is refused. Without the box, the layer is the image area |
| M.11.7.7, page 205 | Distances of 0 between grid points can be written | They are errors, since they give no scale |
| M.11.7.8, page 206 | The channels of a `pxfm` box are numbered in one codestream, but the box is in the header of a layer | They are numbered in the layer, as those of a `cdef` box are. For one codestream the two are the same |
| M.11.7.8, page 206 | The box is to have as many entries as there are channel definitions or components | An entry must be there for each channel that is used, and only one. The count itself is not compared |
| M.11.7.8, page 207 | The mantissa's `Typ` and `Asoc` stand for the pair, and the `Typ` of the exponent is ignored | An exponent is only ever part of a number, whatever its `Typ`. An `Asoc` of 65535 matches no mantissa |
| M.11.7.8 and Table M.24bis, pages 195 and 207 | The table has no row for a mantissa with an exponent | The pair is a floating-point number, so its nominal maximum is 1 |
| Table M.24bis, note 1, page 195 | Numbers beyond the nominal range may be clipped before a conversion | Fixed-point and floating-point ones are clipped to 0 to 1, or -1 to 1 for signed samples. Signed integers cannot exceed their range by more than one step, and are not |
| Table M.24bis, page 195 | A signed integer of one bit has a nominal maximum of 0 | It is refused as a colour |
| M.11.7.6, page 204 | The key is compared with samples that a palette and a `pxfm` box may give another meaning | With the channel's value after the palette, as bits, before the pixel format is applied. The key's size is that of the channel's depth, which only that value has |
| M.11.7.6, page 204 | The key's padding repeats the sign bit, and an unsigned value has none | Zeros for an unsigned channel. Other padding is an error |
| M.11.7.2, page 194 | No order is given between specifications of the same precedence | The first in the file, since they are to describe one colourspace |
| M.11.7.2, page 193 | A signed sample of 0 stands for no light or no colour, and the values of these are not given for sYCC | Its framework of 0 to 255 has them at 0 for lightness and 128 for chroma |
| M.11.7.4.1, pages 199 and 200 | The equation cites a table for the nominal maximum that does not have it | Table M.24bis, which does |

The pictures of a composition depend on these:

| Text | Doubt | Reading and evidence |
|---|---|---|
| M.5.3, page 166 | What the picture is before the first instruction is not stated, nor is a background colour | Transparent, with an opacity of 0. A caller can then put any background under it |
| M.11.10.2.1, pages 210 and 212 | Without WIDTH and HEIGHT, page 210 has the size of the layer. By page 212 the layer is cropped, then turned, and is scaled only when the two are present | The steps of page 212: the cropped and turned layer keeps its size. The two agree for a layer that is neither cropped nor turned |
| M.11.10.2.1, page 212 | No filter is stated for scaling | The nearest sample, by the middle of each, or the first of two that are as near. It is a choice of this decoder, as for the grid of a layer |
| Table M.40bis, page 212 | A flip can be combined with the value for an orientation that is not specified, and the text does not say what is then flipped | It is refused, as reserved values are |
| Table M.40bis, page 212 | Which way a quarter turn runs in samples | Clockwise, as the table says, with the flip after it. The mapping of ISO/IEC 15444-9:2023, C.4.7 (pages 49 and 50) for the same eight values agrees |
| M.5.3.2.2, page 167 | NEXT-USE counts instructions until the layer is used again, and includes the current one | A value of 1 is the next instruction. Repetitions of a set count as they are executed, and so do instructions that are not shown |
| M.5.3.2.2, page 167 | Two layers can be kept for the same instruction, which has one | The pictures end there with an error. Nothing says which of the two it is |
| M.5.3.2.1, page 167 | Whether PERSIST counts for the layers of a sequence that have no life themselves | The one that closes the sequence decides for all of it |
| M.5.3.2.1, page 167 | An instruction without life that does not persist asks for no action. It can be in the middle of a sequence | It is passed over, and the sequence goes on. It still has its layer |
| M.5.3.2.1, page 167 | The instructions can end in a sequence that nothing closes | What is drawn is a last picture, with a time of 0 |
| M.11.10.2, page 210 | TICK is to be ignored when the instructions have no LIFE | They have a life of 0 then, and `tick` is 0 |
| M.11.10.2.1, pages 210 and 211 | Widths and heights of 0 can be written, and a crop beyond the layer | With no width or height, nothing is drawn. A crop beyond the layer is an error |
| M.5.3, page 166, and M.5.3.1 | Precision, rounding and the depth of the picture are not stated | As above. Colour and opacity are each rounded to the picture first, and mixed from there. For samples of 1, 2, 4 and 8 bits, and of 16 in a picture of 16, that scaling is exact. For others the mixture has the error of the rounded opacity, which moves the colour by more than one step where the opacity is low |
| M.11.21, page 224 | A thread inherits the result of the Composition box, and nothing persists from one thread to another, in the same box or in another. A viewer can take thread 1 of one box for the same as thread 1 of the next | By the words: each group starts from the Composition box alone |
| M.11.21, pages 224 and 225 | The pictures of the Composition box that are cut off by the start of a `jclx` box may or may not be part of what it leaves | They are. Only their times are said to change |
| M.11.21, page 224, and M.5.3.2.1, page 167 | A sequence at the end of the Composition box or of a group that nothing closes could go on in the next box | It ends with its box, as at the end of the instructions |
| M.11.21, page 225 | What is shown between the end of one box's pictures and the start of the next is not stated | The last picture stays. `duration` keeps the time that the instructions give |
| M.11.22, page 225 | The box states the number of pictures of each thread. The instructions can make more or fewer | It is an error, once the thread comes to it. Pictures that a later box cuts off are not counted |
| M.5.3.2.3, page 167, and M.11.21 | The Composition box states how many times to play the whole, and the extensions are not named | They are part of the animation, so they are played again with it |
| M.11.21, page 224 | Whether the instructions of a group are repeated for each repetition of its layers is not stated outright | They are not. They run once through the layers of all repetitions, and a set that repeats itself can serve each |

The resolution of a layer and of the picture has no part in this: an instruction
is in samples of both. Copying a layer to the picture does not convert its
colour: grey, sRGB and colour converted to it are the red, green and blue of the
picture.

## What is refused

These are `J2kError::Unsupported`:

- a file whose `ftyp` box does not list `jpx `, and a raw codestream;
- a `cref` box to another file;
- superboxes of one kind more than 32 deep;
- on asking for a codestream, a layer or a composition, a file with a
  [departure](#departures) that leaves a picture in doubt, a fragment in another
  file, and a compression type other than JPEG 2000;
- on asking for a layer, what the next table lists, and whatever its codestreams
  use that is not decoded; and
- on composing the layers, a layer in CMYK, two that are kept for one
  instruction, and instructions with parameters that are reserved, whose length
  is then not known, or with a reserved rotation. `JpxInstructionSet::reserved`
  names what is, and only the instructions of the thread that is asked for count.

| What a layer has | Why it is refused |
|---|---|
| YCbCr(1) to YCbCr(3) (1, 3 and 4), YCCK (13) | The matrix is in Rec. ITU-R BT.601-5, and the primaries of the first in BT.709-4 |
| PhotoYCC (9) | Photo CD documents define it |
| CIEJab (19) | CIE Publication 131 defines it |
| e-sRGB (20), e-sYCC (24) | PIMA 7667 defines them |
| ROMM-RGB (21) | ISO 22028-2 defines it |
| YPbPr (22 and 23) | Rec. ITU-R BT.709-3 defines them |
| scRGB, in colour and grey (25 and 26) | IEC 61966-2-2 defines it |
| CMY (11) | No conversion to another colourspace is stated, and there is no label for it |
| CIELab without parameters, or for another illuminant than D50 | No default illuminant is stated here, and the white points of the others are not |
| The vendor method | It has no meaning that the file states |
| Some values of the parameterised method | [Colour code points](colour-code-points.md#code-points) has the reason for each. Texts that are not at hand would be needed for PQ and HLG only |
| A signed channel of CMYK or for an ICC profile | The value of 0 is not stated for the first, and the ICC does not define the second (page 193) |
| CMYK with an opacity | There is no colour model for the two together |
| Premultiplied opacity with colour that is converted, or with bi-level samples where 0 is white | The conversion is not of the premultiplied values |
| Opacity that differs between colours, several channels of one colour, or a colour of the whole image | How to combine them is not stated for a rendered image |
| A sample that is not a number, and a palette index beyond the table | They have no colour |
| Components that a CRG marker segment moves | As in JP2 files |
| A codestream that the `creg` box of a second or later `jclx` box names in two ways | [Readings of doubtful text](#readings-of-doubtful-text) has them |

The texts that the table names are not at hand.

No reference to another file, whether by path or by HTTP, is ever followed.

`inspect`, `decode` and the other entry points refuse a file that lists only
`jpx `, since it asks for its layers to be rendered.
[Departures](#departures) says what they do with a file of brand `jpx ` that also
lists `jp2 ` or `jph `.

Errors in the file are `J2kError::InvalidInput` or `J2kError::TruncatedInput`.
They include headers that do not match the codestreams in number, a codestream
without an `ihdr` box, a palette without a mapping, `opct` beside `cdef`, `creg`
boxes in some layers and not in others or for codestreams that are not at the
top level, and any count or length that its box does not bear out. So are the
counts of a `jlxi` box that are not those of its `jclx` box, one that leaves out
what only the last box can, and repetitions that do not fit the codestreams. In a
layer,
so are a colour without a channel, a definition, pixel format or key that does
not fit the channels, bi-level samples of more than one bit, signed integer
opacity, and components of another format than the file states.

## Bounds

A count is compared with the bytes that state it before anything is stored, and
a `bpcc` box with the 16,384 components that a codestream can have at most.
Everything borrows from the file unless a reference joins pieces of it. A small
file can refer to the same bytes many times, so `JpxLimits` bounds the work:

- `max_boxes`, 65536 by default, counts every box each time that it is read; and
- `max_bytes`, 256 MiB by default, counts the bytes that references and defaults
  cause to be read again. It also bounds a codestream that has to be joined.

For a layer, `max_bytes` bounds all of its codestreams that have to be joined,
together. `DecodeLimits::max_output_samples` bounds the points of the layer times
its channels or planes, whichever are more, and the samples of all the components
that it uses. Both are compared before anything is decoded. A component is
decoded once, however many channels it makes. The bound on
[ICC colour](jp2-presentation.md#any-icc-profile) counts the points of the layer.

For a picture of a composition, `max_output_samples` also bounds its points times
four, before anything is allocated. The pictures are kept as one or two buffers of
16 bits a sample, the second only if an instruction does not persist. A thread
that more than one `jclx` box adds to has another. An
instruction can use a layer any number of times, so `JpxFrameLimits` bounds the
work and what is kept for each picture:

- `max_frame_instructions`, 65536 by default, counts the instructions executed,
  those that show nothing included;
- `max_frame_samples`, 2^30 by default, counts the samples that are decoded,
  rendered and drawn, the bytes of codestreams and ICC profiles, the channels and
  the colour specifications of each layer, and a picture's samples for each one
  that is left out before it; and
- `max_held_samples`, 2^28 by default, counts the samples of the layers that are
  kept for a later instruction. A layer is decoded once for as long as it is
  kept.

A Composition box whose instructions have no end leaves nothing that a thread
could start from. Its pictures come up to the start of the first `jclx` box, and
then one of the limits is reached.

Past any of these, the result is `J2kError::LimitExceeded`. A cross-reference cannot
stand for another one directly, and one that leads back to itself runs into the
depth or the box limit.

## Evidence

The [repeatable picture comparison](qualify-jpx.md) checks complete layers
and frames against project-authored maps. It distinguishes a reader giving
the background alone from one giving a composed picture.

This is implemented from the text and self-checked, but for what
[other programs](#as-read-by-other-programs) could read and for
[three measured files](#annex-h-of-isoiec-15444-4). The tests in
`crates/emuella-j2k-container/src/jpx/tests.rs` build files box by box and compare what is read with values worked by hand. They
cut a file that has every kind of superbox at every byte, change each of its
bytes, and state hostile sizes, counts, depths and references. The tests in
`crates/emuella-j2k-core/src/jpx_tests.rs` decode Part 2 codestreams from one
piece, from fragments and from a `j2cx` box, and compare every sample with that
of the codestream alone.

Layers are self-checked too. The tests in
`crates/emuella-j2k-core/src/jpx/layer/tests.rs` build files of one and several
codestreams, and compare each layer with samples worked by hand from the clauses:
registration with scales, offsets and cut areas, palettes and definitions across
codestreams, each kind of opacity, each pixel format, and each colourspace of the
table above. The expected CIELab colours come from a separate calculation from
the published primaries and white points. Those of code points have [tests of their
own](colour-code-points.md#evidence). Files that JP2 readers open too are
compared with `decode`, which covers sYCC with and without subsampling, ICC
profiles and opacity at 8 and 12 bits. A layer with two codestreams, a palette, definitions, pixel formats and
registration is cut at every byte, and has each byte changed.

So are the pictures of a composition. The tests in
`crates/emuella-j2k-core/src/jpx/composition/tests.rs` compare each picture and
its time with values worked by hand: offsets, crops, all eight orientations,
scaling, both kinds of opacity over opaque, partly opaque and empty pictures, 8
and 16 bits, sequences, layers that do not persist, layers that are used again,
and sets that repeat with and without an end. They state instructions that never
make a picture and hostile sizes, cut a file whose instructions have every
parameter at every byte, and change each of its bytes. These are internal
checks.

Layer extensions and presentation threads are implemented from the text and
self-checked in the same way. The tests in
`crates/emuella-j2k-container/src/jpx/tests/extensions.rs` compare the numbers of
codestreams and layers, registrations and number lists of several boxes with
values worked by hand from page 224, and state billions of repetitions. Those in
`crates/emuella-j2k-core/src/jpx/composition/tests/threads.rs` do the same for
every picture of several threads, with its start and its time: groups that follow
their repetitions, boxes with fewer threads than others, pictures that a later
box shortens or leaves out, and threads without an end. Both cut a file at every
byte and change its bytes.

Writing is implemented from the text and self-checked. The tests in
`crates/emuella-j2k-core/src/jpx/write/tests.rs` compare whole files, byte for
byte, with ones worked by hand from the text: the least that a file can have,
every box that describes a codestream or a layer, each colour method, a
composition with two extensions and metadata in every place, codestreams in pieces
and in nested groups, and the baseline. Each file is then read, and some are
rendered and composed. Those in `tests/refusals.rs` make one change at a time to
a description that is written, and check that the rule it breaks is the one that
is named. They cut a codestream at every byte and change each of its bits. Those in
`tests/part_2.rs` write codestreams with component stages, and compare each layer
that is read back with the samples that were encoded.

The C, Python and WebAssembly adapters write by the same function. Their tests
describe files that the facade wrote, by hand and from what reading them gives,
and require the same bytes, and the same refusals of descriptions that are
changed. Those of the command line require the bytes that the facade writes of
what the options describe.

Two fuzz targets are in the codestream fuzz workspace:

- `jpx_read` takes any bytes as a file. Of a file that is read, it takes the
  first and the last codestreams, layers and threads. A codestream must be the
  bytes that the file says. A layer must be of codestreams that are there, and be
  whole planes within their precision. The pictures of a thread must be of one
  form, and none may start before the one before it has ended. The numbers of an
  `nlst` box must be there for each repetition and no other, and no error may be
  `J2kError::InternalInvariant`.
- `jpx_write_round_trip` describes files of its input's choosing: codestreams of
  either block coder in one piece, several or groups, palettes, opacity,
  registrations, a composition, an extension with its threads, and metadata. Every
  one of these must be written. It compares the samples of the layers, and when
  each picture of an extension is shown, with an account of its own. Then it
  changes the description, which must be refused by a rule or give a file that is
  read, damages the file, and does as `jpx_read` does.

### As read by other programs

As a check from outside, not kept in the repository, the installed programs were
given 22 files of the writer. None of them set what a result should be.

| Program | What it did |
|---|---|
| OpenJPEG 2.5.4, and ImageMagick 7.1.2 by way of it | Read 20 as JP2 files, each as its first codestream with the colour, palette and channel definitions of the `jp2h` box. The greyscale, sRGB, palette and opacity samples are those of the first layer here, and sYCC is within 1 of it. Its colours for CMYK and CIELab were not compared |
| FFmpeg 9.0.2 | Read the same 20, each codestream as a picture of its own. The samples of greyscale and sRGB are those of the codestreams, those of 12 bits shifted up to 16 |
| OpenJPH 0.32.0 | Read the file whose codestream has high-throughput blocks, with the same samples |
| `file` | Named all 22 as JPX files |

The files were greyscale, sRGB of 8 and 12 bits, sYCC, CMYK and CIELab, with
opacity by a `cdef` or an `opct` box, a palette, the baseline brand, metadata,
resolutions, two layers, two registered codestreams of the same and of half the
size, compositions with offsets and turned layers, an extension, and a codestream
in a `j2cx` box. The two that nothing read have a codestream in pieces, in order
and out of order: no reader in that comparison found the `ftbl` box.
No JPX file that holds a codestream with extensions of Part 2 was given to another
program.

So other programs have checked the structure of the written files up to their
codestreams, and the colour, palette and `cdef` boxes in `jp2h`. None of the readers in that comparison
reads a `jplh`, `creg`, `comp` or `jclx` box, or writes a JPX file. Registration,
composition, threads, pieces and every reading above on the samples of a layer or
a picture have no independent confirmation from that survey. The files of
Annex H provide separate measurements.

### Annex H of ISO/IEC 15444-4

The three JPX files of Annex H break rules, all of which leave their pictures
certain, and every picture is given. [Annex H JPX files](testing.md#annex-h-jpx-files)
has how far each is from its reference. Annex H is informative and states no
bounds, so these are measurements and support no claim of conformance.
