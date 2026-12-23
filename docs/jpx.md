# JPX files

`read_jpx` reads the structure of a JPX file: its codestreams, the headers that
describe them and the compositing layers, its reader requirements and its
metadata. `read_jpx_codestream` gives the bytes of any one codestream, for the
entry points that take a raw codestream. No compositing layer is rendered yet,
nothing is composed or animated, and no JPX file is written.

Clauses that name no part are of ISO/IEC 15444-2:2021 (Rec. ITU-T T.801),
retrieval revision `cfb91bb6371f797e23b4a589faa555746fef4be6`. Those that name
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
| `jpch` | M.11.6, pages 190 and 191 | None, or one for each codestream, in the codestreams' order | Whether its `ihdr` box says that there is a `jp2i` box |
| `jplh` | M.11.7, pages 191 and 192 | A header for each compositing layer, in order | |
| `ihdr`, `bpcc` | M.11.5.1 and M.11.5.2, pages 188 to 190; Part 1 I.5.3.2 | Size, components, depths and compression type | Whether the depths are those of the codestream |
| `pclr`, `cmap` | Part 1 I.5.3.4 and I.5.3.5 | The palette, and what each channel is made from | |
| `cgrp`, `colr` | M.11.7.1 to M.11.7.3, pages 192 to 199 | Every specification, by any of the five methods | What an ICC profile, a vendor's method or an enumerated colourspace holds. Whether a `cgrp` box has a `colr` box of a method that is read |
| `cdef` | M.11.7.5, pages 202 and 203 | The kind and association of each channel | Whether the channels exist |
| `opct` | M.11.7.6, pages 203 and 204 | The kind of opacity, and the key colour | Whether the key fits the channels |
| `creg` | M.11.7.7, pages 204 to 206 | The codestreams of a layer, and where each lies on the layer's grid | |
| `res `, `resc`, `resd` | Part 1 I.5.3.7 | As in a JP2 file, but other boxes can be beside `resc` and `resd` | |
| `pxfm` | M.11.7.8, pages 206 and 207 | What the bits of each channel stand for | Whether each channel is there once |
| `comp` | M.11.10, pages 208 to 212 | At most one, at the top level. Only that it is there | Its contents |
| `jclx` | M.11.21, pages 222 to 225 | Only the number of them. A `comp`, `jpch` and `jplh` box are before the first, and none after it | Its contents, and so the codestreams, headers and layers that it describes |
| `j2cx`, `j2ci` | M.11.23 and M.11.24, pages 225 to 227 | The codestreams inside, after all of the top level, and before any `mdat` or `free` box in the same `j2cx` | The advised length in `j2ci` |
| `asoc`, `grp ` | M.11.11, pages 212 to 214; M.11.25, page 227 | The boxes inside, with their parent | |
| `nlst` | M.11.12, page 214 | Each number, as a codestream, a layer or the rendered result. Only in `asoc` and `grp ` | Whether the codestream or layer exists |
| `lbl ` | M.11.13, page 215 | UTF-8 text without the characters that the text excludes | |
| `uuid`, `bfil` | Part 1 I.7.2; M.11.14, pages 215 and 216 | The UUID, and the rest as bytes | |
| `xml `, `uinf`, `jp2i`, `roid`, `chck`, `mp7b`, `drep`, `dxml`, `hxml` | M.11.15 to M.11.19, pages 216 to 222; M.11.26 and M.11.27, pages 227 and 228; Part 1 I.6 and I.7 | The bytes | Their contents |
| `mdat`, `free` | M.11.9 and M.11.20, pages 208 and 222 | Skipped. Fragments point into `mdat` | |

Metadata is listed wherever it lies: at the top level, inside any superbox of
the table, and inside associations and groups to a depth of 32. The exceptions
are `comp`, `jclx`, `drep` and `uinf` boxes, whose contents are not read.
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

## Decoding a codestream

`read_jpx_codestream` borrows the codestream, or joins its fragments. Decode the
bytes with `decode` in component mode or any other entry point for raw
codestreams. This serves codestreams with the
[Part 2 extensions](part2-signalling.md) that the decoder admits, which JP2 and
JPH files may not hold. The samples are the codestream's components. The
palette, channels, colour and registration that the file gives are not applied.

The codestream must have the width and height of its `ihdr` box, and its number
of components when it uses no Part 2 extension.

## Departures

Some files break a rule of Annex M in a way that leaves their structure clear.
`read_jpx` describes such a file, and `JpxFile::departures` lists each rule that
it breaks, once, with the position of the first box that does.
`read_jpx_codestream` gives no codestream of such a file, and refuses it by the
name of the rule.

The existing entry points for JP2 and JPH files do not look for departures. They
still decode a file of brand `jpx ` that also lists `jp2 `, as the JP2 file that
it says it is, when it breaks one of these rules. That stays, so that what they
give for a file does not change. When such a file lists `jph `, they refuse it as
before, since a JPH file has that brand itself.

| `JpxRule` | Text | The rule |
|---|---|---|
| `MinorVersion` | M.8, page 175 | The minor version is 1 when the brand is `jpx ` |
| `RequirementsAfterFileType` | M.11.1, page 182 | `rreq` follows `ftyp` immediately |
| `FragmentsListed` | M.11.1, pages 182 to 185 | `rreq` lists feature 13 or 14 for codestreams in fragments that are in order or out of order in this file |
| `BaselineFragmentOrder` | M.9.2.5, page 177 | In a file that lists `jpxb`, or `jhxb`, whose rules are the same (M.9.2, page 175), the first layer's fragments are in this file and in order |
| `BaselineHeaderPosition` | M.9.2.7, page 177 | In such a file, `jp2h` is before the first `jp2c`, `ftbl`, `mdat`, `jpch` and `jplh` box |
| `CrossReferencePlace` | M.11.4, page 188 | `cref` is only in `jpch`, `jplh` and `asoc` boxes |

The other rules of the baselines are not checked. An error of any other kind is
an error of the reading.

## Readings of doubtful text

| Text | Doubt | Reading |
|---|---|---|
| M.8, page 175 | The minor version is said to be 1 beside a rule on files whose brand is `jpx `, without saying whether it is for others too | It is for that brand. A file of another brand has the version that its own standard gives |
| M.5.1.1, page 164, and M.11.23, page 225 | Without `creg` boxes, each codestream is a layer. The other text wants a codestream at the top level for each layer that no `jclx` box describes | Without `creg` and `jclx` boxes, `layers` counts every codestream, those in `j2cx` boxes too. `jplh` boxes may not outnumber the codestreams of the top level |
| M.11.12, page 214 | It describes `nlst` as part of an association, and does not say that it is nowhere else | It is an error outside `asoc` and `grp ` boxes |
| M.11.7.2, page 195 | The values of APPROX that are legal are for files of brand `jpx ` | In a file of another brand, any value is read |
| M.11.4, page 188 | A `cref` box in a `cgrp` box is not directly in one of the boxes that the rule names, but a `cgrp` box is itself in a `jplh` box | The strict one: it is a departure. The colour is still read |
| M.11.4, page 188, and the note of M.11.25, page 227 | The note speaks of `cref` in a `grp ` box, which the rule does not name | It is read there without a departure, since a group's boxes are as if they were beside it |
| M.11.1, pages 182 to 185 | The list of features is accurate as far as the writer knows, and a note admits an empty one | A writer knows how it fragments a codestream, so a missing 13 or 14 is a departure. No other feature is compared |
| M.11.5.2, page 190, and Part 1 I.5.3.2, page 171 | Part 1 has no `bpcc` box for components that are all the same. Part 2 calls the box optional then | It is read, and must agree with the `ihdr` box |
| M.11.7.6, pages 203 and 204 | The conditions of Table M.34 are the reverse of the text and of Table M.33 | The text and Table M.33: the key colour is there for type 2 only |
| M.11.8 and M.11.23, pages 208 and 225 | One has `jp2c` at the top level only, and the other puts it in `j2cx` | It is read in both |
| M.11.26 and M.11.27, pages 227 and 228 | The types of these two boxes are given as `dxml` and `hxml`, and as hexadecimal values that spell `xmld` and `xmlh`. Table M.13 repeats both | Either is read, and `JpxMetadataBox::box_type` says which it was |
| Table M.13, page 182 | It names the type of the Intellectual Property box as `ipr`, with the hexadecimal value of `jp2i` | `jp2i`, as Part 1 has it |

No pixel depends on any of these readings yet.

## What is refused

These are `J2kError::Unsupported`:

- a file whose `ftyp` box does not list `jpx `, and a raw codestream;
- a `cref` box to another file;
- superboxes of one kind more than 32 deep; and
- on asking for a codestream, a file with a departure, a fragment in another
  file, and a compression type other than JPEG 2000.

No reference to another file, whether by path or by HTTP, is ever followed.

`inspect`, `decode` and the other entry points refuse a file that lists only
`jpx `, since it asks for its layers to be rendered.
[Departures](#departures) says what they do with a file of brand `jpx ` that also
lists `jp2 ` or `jph `.

Errors in the file are `J2kError::InvalidInput` or `J2kError::TruncatedInput`.
They include headers that do not match the codestreams in number, a codestream
without an `ihdr` box, a palette without a mapping, `opct` beside `cdef`, `creg`
boxes in some layers and not in others or for codestreams that are not at the
top level, and any count or length that its box does not bear out.

## Bounds

A count is compared with the bytes that state it before anything is stored.
Everything borrows from the file unless a reference joins pieces of it. A small
file can refer to the same bytes many times, so `JpxLimits` bounds the work:

- `max_boxes`, 65536 by default, counts every box each time that it is read; and
- `max_bytes`, 256 MiB by default, counts the bytes that references and defaults
  cause to be read again. It also bounds a codestream that has to be joined.

Past either, the result is `J2kError::LimitExceeded`. A cross-reference cannot
stand for another one directly, and one that leads back to itself runs into the
depth or the box limit.

## Evidence

This is implemented from the text and self-checked: no other program has read
the test files. The tests in `crates/emuella-j2k-container/src/jpx/tests.rs`
build files box by box and compare what is read with values worked by hand. They
cut a file that has every kind of superbox at every byte, change each of its
bytes, and state hostile sizes, counts, depths and references. The tests in
`crates/emuella-j2k-core/src/jpx_tests.rs` decode Part 2 codestreams from one
piece, from fragments and from a `j2cx` box, and compare every sample with that
of the codestream alone.
