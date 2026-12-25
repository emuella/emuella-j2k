# Motion JPEG 2000

`Mj2Movie::read` reads a Motion JPEG 2000 (MJ2) file: its tracks, their timing
and their samples. An `Mj2Frame` decodes its pictures, whole, by field or in
part, as components or rendered. `Mj2Track::sample_at` applies the edit list.
Samples of audio are given as they are stored, with their description, and are
not decoded. [`Mj2Writer`](#writing) writes such a file a frame at a time.

`emuella_j2k_container::mj2` finds everything in the file, and
`emuella-j2k-core` decodes and writes. The facade offers both under the names that start
with `Mj2`. The [C interface, the Python binding, the command line and the
WebAssembly package](adapters.md#motion-jpeg-2000) read and write such files
through it.

Clauses that name Part 3 are of ISO/IEC 15444-3:2007, retrieval revision
`f3a61550b0f5964081650e1d1fa109da57631fb2`. Those that name Part 12 are of
ISO/IEC 14496-12:2026, and those that name Part 1 are of ISO/IEC
15444-1:2024, retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`.
Pages are PDF pages.

## Two editions of one text

Part 3 takes the ISO base media file format from ISO/IEC 15444-12:2005, which it
calls technically identical to ISO/IEC 14496-12 (clause 2, page 7). This project
holds the 2026 edition of the latter and not the 2005 one. Three things that it
does hold say something of the older text:

- Part 3 itself, which names the boxes and fields that it relies on, and says
  that features added to Part 12 later are optional for MJ2 (Annex E, pages 30
  and 31, informative).
- Part 12 Annex E.2 (pages 254 to 256), which lists what readers of the format's
  first version need.
- The version fields of the boxes, since an older reader refuses or skips a
  version that it does not know.

Where these do not settle a difference, and it would change a picture or a time,
the file is refused by the name of the box.

## Every box that is read

The last column says "None found" where neither Part 3 nor Part 12 shows a
difference that matters here. That is not proof that the 2005 text has the same
words.

| Box | Text | Used for | Difference between the editions, or doubt |
|---|---|---|---|
| `jP  ` | Part 3 4.3 and 4.7, pages 8 and 10; Part 1 I.5.1, page 166 | Must be first, with its fixed contents | None: Part 12 has no such box. |
| `ftyp` | Part 3 clause 5, page 10; Part 12 5.2, page 26 | Must be second. `mjp2` must be both the brand and in the list | Part 12 now has a rule for files without this box. Part 3 requires the box. |
| `moov` | Part 12 7.2.1, page 34 | Holds the rest. Exactly one | Part 12 now has a compressed form, `!mov`, which is refused. |
| `mvhd` | Part 12 8.2.2, pages 39 and 40; Part 3 4.6, page 9, and clause 7, page 13 | Movie timescale, duration, rate, volume and matrix | None found. Versions 0 and 1 are read. |
| `trak` | Part 12 8.3.1, page 41 | One for each track | None found. |
| `tkhd` | Part 12 8.3.2, pages 41 to 44; Part 3 4.6, pages 9 and 10 | Identifier, flags, duration, layer, volume, matrix and display size | Whether the 2005 text has the flag that makes the size a ratio is not known. It is reported and nothing here acts on it. |
| `edts`, `elst` | Part 12 8.6.5 and 8.6.6, pages 65 to 68 | The edits, with their times as stored | Part 12 now has a flag that repeats the list. It also admits rates that the first version does not (Annex E.2, page 256). Both are refused. |
| `mdia` | Part 12 8.4.1, page 49 | Holds the media boxes | None found. |
| `mdhd` | Part 12 8.4.2, pages 49 and 50 | Media timescale, duration and language | None found. The later `elng` box gives a longer language tag and is skipped. |
| `hdlr` | Part 12 8.4.3, pages 50 and 51 | `vide` and `soun` tracks are read | None found. Handlers added later make a track that is listed and not read. |
| `minf` | Part 12 8.4.4, page 51 | Holds the media information | None found. |
| `vmhd` | Part 12 12.1.2, page 189; Part 3 4.6, page 10, and clause 7, page 13 | Graphics mode and its colour | Part 12 defines one mode. Part 3 defines five, and Part 3 takes precedence (clause 4, page 8). |
| `smhd` | Part 12 12.2.2, page 195; Part 3 clause 7, page 13 | Balance | None found. |
| `dinf`, `dref` | Part 12 8.7.1 and 8.7.2, pages 68 to 71 | Whether the samples are in this file | Part 12 now has entries that count offsets from an `imda` box. They are refused, as is another file. The flag that says the samples are in this file is honoured on `urn ` too, though Part 12 asks for `url ` with it. |
| `stbl` | Part 12 8.5.1, pages 52 and 53 | Holds the tables | None found. |
| `stsd` | Part 12 8.5.2, pages 53 to 55; Part 3 6.1, pages 10 to 12 | The sample entries | Part 12 now has version 1, for a newer audio entry. It is read as version 0 for video and refused for the audio of Part 3. |
| `mjp2` | Part 3 6.1, pages 10 to 12; Part 12 12.1.3, page 190 | Size, resolution, depth, and the boxes below | None found in the fields. |
| `jp2h` | Part 3 6.1, page 10; Part 1 I.5.3, pages 168 to 181 | As in a JP2 file, through the same code | Not a box of Part 12. The `colr` box that Part 12 puts beside it has another layout, and is skipped. |
| `fiel` | Part 3 6.1, pages 11 and 12 | One or two codestreams in a sample, and their order | Not a box of Part 12. |
| `orfo` | Part 3 6.1, pages 11 and 12 | How the material was scanned | Not a box of Part 12. |
| `jp2p` | Part 3 6.1, pages 11 and 12 | Profiles, as brands | Not a box of Part 12. |
| `jp2x` | Part 3 6.1, pages 11 and 12 | The start of each codestream | Not a box of Part 12. |
| `jsub` | Part 3 6.1, page 12, and Annex C, pages 25 and 26 | Where chroma samples lie | Not a box of Part 12. |
| `pasp`, `clap` | Part 12 12.1.4, pages 190 and 191 | The shape of a pixel, and the part of the picture to show. Only the numerators of the offsets in `clap` may be zero or negative | Part 3 does not name them, and whether the 2005 text has them is not known. They are reported, and frames are not changed. |
| `raw `, `twos` | Part 3 6.1, pages 10 to 12; Part 12 12.2.3, pages 195 to 197 | Channels, sample size and rate | Part 12 now has a second layout, for version 1 of `stsd`, which is refused. Sample times use the media timescale and do not depend on the rate. |
| `srat` | Part 12 12.2.3, pages 195 to 197 | A rate that the audio entry's own field cannot hold | Newer than Part 3, so a reader of its time knows only the field. Both are reported, as `sampling_rate` and `sample_rate`. Part 12 gives the box precedence. |
| `stts` | Part 12 8.6.1.1 and 8.6.1.2, pages 56 to 58 | Decoding times and durations | Part 12 forbids a duration of zero except for the last sample. Whether the 2005 text did is not known. Such a file is an error. |
| `ctts` | Part 12 8.6.1.3, pages 58 to 60 | Composition times | Version 1, with signed offsets, is not needed for the first version (Annex E.2, page 256). It is refused. |
| `stsz`, `stz2` | Part 12 8.7.3, pages 71 and 72 | The size of each sample | None found. |
| `stsc` | Part 12 8.7.4, pages 72 and 73 | Which samples are in which chunk | None found. A run of chunks without samples is an error here. Part 12 does not forbid it by name. |
| `stco`, `co64` | Part 12 8.7.5, page 73 | Where each chunk is, from the start of the file | An offset from an `imda` box is new, as above. |
| `jp2c` in a sample | Part 3 6.1, page 11 | The codestream of a frame or field | Not a box of Part 12. The last box of a sample may have a length of zero. |

Box headers follow Part 12 4.2.2 (pages 22 and 23), with 32-bit and 64-bit
lengths. A length of zero is allowed for the last box of the file and of a
sample, and nowhere else.

Any other box is skipped, as Part 3 asks (clause 4, pages 7 and 8), and so are
bytes after the last field that is known of a box with a version. In
particular, `stss` and `stsh` say which samples can be decoded alone, and every
sample of MJ2 can (Part 3 Annex E, pages 29 to 31, informative).

A file may be a JP2 file too (Part 3 4.3, page 8). `Movie::read` then reads
only the movie and `parse` only the still image.

## What the reader reports

`Mj2Movie::read` takes the bytes of a whole file. The names below are those of
the facade. `Mj2Movie` and `Mj2Track` hold the fields of the headers.
Fixed-point numbers stay as stored, and a duration that the file says is not
known is `None`.

`Mj2Track::frame(index)` returns an `Mj2Frame` with one `Mj2Codestream`, or with
two where the sample entry says that a sample has two fields. Each is a `prefix`
from the sample entry and a `body` from the sample, both borrowed. The
codestream is one followed by the other. The prefix is empty in a file without a
`jp2x` box, and `body` is then the codestream whole.

`Mj2Track::sample(index)` returns the sample's bytes, offset, sample entry,
decoding time, duration and composition time, in units of the media's timescale
and before any edit. It serves audio also: the sample table says how many bytes
a sample has, and `Mj2AudioDescription` what is in them. `frames_from` and
`samples_from` read on in order.

A file may hold tracks that MJ2 readers need not support (Part 3 4.4, page 8). A
track with another handler, or with no sample entry of a format in the table
above, is listed as `Mj2Media::Other` and does not stop the file from being
read. Its sample tables, data references and edits are not looked at. Asking for
its samples is refused by the name of its format or handler.

## Pictures

The JP2 Header box in a sample entry applies to each frame as that of a JP2 file
does to its image (Part 3 6.1, page 10). So a picture is decoded as the JP2 file
that the header and the codestream make, by the code that decodes JP2 files.
Its colour, palette, channels and opacity are the same as in that file, and so
are the requests that are refused. An error has no offset, since a codestream
may be in two places of the MJ2 file.

Part 3 describes a frame by the codestream of a JP2 file, which is one of Part 1.
So a codestream that uses an extension of Part 2 is refused as a JP2 file with
the same codestream is, by the same error, even where this project decodes the
bare codestream. That holds for a field also. `write_frame` does not take one.

| Request | Function of `Mj2Frame` | As for a JP2 file |
|---|---|---|
| A whole picture, rendered or as components | `decode` | `decode` |
| Components of a region or a tile, or at a lower resolution | `decode_partial` | `decode_partial` |
| A rendered region or tile, or at a lower resolution or quality | `decode_rendered_partial` | `decode_rendered_partial` |

`Mj2Picture` says which picture of the frame. Where a sample has two fields:

- `FirstField` and `SecondField` are as stored, which is also the order in which
  they are shown. `TopField` and `BottomField` go by lines.
- The header's height is that of the frame. The top field has half of its lines,
  rounded up, and the bottom field the rest (Part 3 6.1, page 11). A codestream
  of another height is an error.
- `Frame` puts each line back in its place: line `n` of the top field is line
  `2n`, and that of the bottom field line `2n + 1`. Nothing is interpolated. A
  frame whose fields were scanned at two times shows both.
- A component with fewer lines than the picture, or one at a lower resolution,
  is put together in the same way, line by line. Its height is the sum of its
  heights in the fields, and this can be one more than in a frame coded whole.
- A region of a frame must have a line of each component that is asked for in
  each field that the region touches. If it has none, the region is an
  `InvalidParameter`, as in a file of that field.
- `max_output_samples` is for the whole frame. The fields are decoded in turn,
  so a frame that only its bottom field takes over the limit is refused when the
  top one has been decoded.
- These are refused for `Frame` and can be decoded as fields: an order that the
  `fiel` box says is not known, fields that do not start at the first line of
  their reference grids, fields whose components differ, and a tile, since each
  field has its own.

Where an order is not known, a field may have either of the two heights.

### What must agree

Part 3 says that the sample entry, the JP2 Header box and the codestream agree,
as closely as their formats allow, and that a reader may reject a file where
they do not (6.1, page 11). When a picture is decoded, these are
`InvalidInput`:

- A width, height, component count or precision that differs between the header
  and the codestream, as in a JP2 file.
- A depth other than the one that the header calls for: 0x20 where a channel is
  opacity, otherwise 0x28 for greyscale and 0x18 for colour. Greyscale is known
  from the enumerated colour space or the ICC profile. In another colour space,
  either of the last two will do.
- A resolution that differs from that of a `res ` box in the header. A header
  without the box is not compared. Each number may be out by one in its last
  place. The sample entry gives pixels to the inch of the component with the
  most of them, and the header points of the reference grid to the metre. A
  header can have a resolution of capture and one for display. The text does not
  say which the sample entry repeats, so either will do. One that is too high
  for the sample entry's field is not compared.

The codestreams of such a file can still be taken from `Mj2Frame` as bytes.

### What is reported and changes no picture

| Reported | Why it is left to the caller |
|---|---|
| `clap`, `pasp` | They say which part to show and in what shape, and not what the samples are. Part 3 does not name them. |
| A `clap` that is larger than the frame, or partly outside it | Part 12 asks for a positive width and height and says where the centre is (12.1.4, pages 190 and 191). It sets no limit by the size of the frame. So the box is reported as it is, the writer takes it, and what to show beyond the frame is for the caller to decide. |
| Track size, matrix and layer, graphics mode, and the flag that makes the size a ratio | They say how a player composes tracks (Part 3 4.6, pages 9 and 10; Part 12 8.3.2, pages 42 and 43). |
| A disabled track | Part 12 treats it as if it were not there (8.3.2, page 43). It has `enabled` false, and can be read. |
| `jsub` | Part 3 offers its factors as help to a decoder (6.1, page 12). Its annex on them is informative and does not settle the unit of its offsets. Chroma is repeated over the pixels that it covers, as for a JP2 file. |
| `orfo` | It says how the material was scanned before it was coded. |

## Time

`Mj2Track::sample_at(time, timescale)` finds what a track shows at a time of its
movie, and serves audio also. The time is a fraction of a second in any units.
No arithmetic is rounded except the media time in the result, which is rounded
down.

- Without an edit list, the media starts with the movie (Part 12 8.6.5, page
  65).
- Edits follow each other from the start of the movie. An empty one shows
  nothing, one at the normal rate plays from its media time, and one with a rate
  of zero holds the sample at its media time (Part 12 8.6.6, pages 65 to 68). An
  edit need not start where a sample does.
- A sample covers the times from its composition time for as long as its
  duration.
- The result is `None` before the media starts, in an empty edit, after the last
  edit, and where an edit reaches a time before the first sample or after the
  last. Part 12 does not define what a player shows in that last case (8.6.1.4,
  page 60).

These can be read in two ways. They are `Unsupported`, for the times that they
affect:

| Refused | The readings |
|---|---|
| Two samples that cover one time | Which of them is shown is not stated. |
| A time that no sample covers, between two that do | The sample before it is held, or nothing is shown. |
| A time after the start of a last sample without a duration | The sample lasts, or it does not. Its start alone is certain. |
| A time at or after the start of a last edit without a duration | In a fragmented movie it is the rest of the media (Part 12 8.6.6). Elsewhere the text does not say. |

For example, if the last sample starts at 2002 units of a 30 000 Hz media
clock and has no duration, a request at 4004/60000 seconds without edits
finds it. At 4005/60000 seconds even the extra half unit makes the result
`Unsupported`. A dwell edit at 2002 holds the exact start throughout the edit.

An edit without a duration that is not the last shows nothing.

Part 3 names the edit list only in an informative annex (Annex E, page 30), and
says nothing about how it maps times. The rules here are those of the 2026 text.
All of the timing on this page, of samples and of edits, was read from and
checked against that edition of Part 12 (ISO/IEC 14496-12:2026). Part 3 cites
the 2005 edition, which this project does not hold. The table under
[Boxes](#boxes) says where the two may differ.

## What is refused

These are `Unsupported`, and name the box or format:

| Refused | Why |
|---|---|
| `mvex`, `moof`, `!mof` | Fragmented movies are out of scope. No normative clause of Part 3 requires them. Its informative Annex E lists them (page 30), so this is a doubt. |
| `!mov` | A compressed movie box is newer than Part 3. |
| `url `, `urn ` and other data references that are not to this file | The samples are elsewhere. A reference that no sample entry names is ignored. |
| `encv`, `enca` | The samples are encrypted. The file is refused only where it has no other video. |
| `elst` with the repeating flag, or a rate that is not 0 or 1 | See the table above. |
| `elst` without entries | The text does not say whether the media is then shown whole or not at all. |
| `ctts` version 1 | See the table above. |
| `raw ` and `twos` in `stsd` version 1 | See the table above. |
| `mjp2` with a frame count other than 1 | Part 3 has one frame in a sample. |
| Any version of a box above that the table does not name as read | An older reader would not know its layout. |

These are errors in the file, `InvalidInput` or `TruncatedInput`:

- a box that is missing, repeated, out of place, too long for what holds it, or
  too short for its fields;
- no `mjp2` video track, or two tracks with one identifier;
- a timescale of zero, a projective matrix, an empty last edit, a pixel side of
  zero, a size or a denominator in `clap` that is not above zero, or a value
  that the text does not define for the fields of a frame;
- sample tables that do not agree with each other on the number of samples and
  chunks, or a chunk that is not wholly in the file;
- a sample entry whose width or height differs from its image header (Part 3
  6.1, page 11, lets a reader reject such a file). An image wider or higher than
  65535 cannot be stated in the sample entry, and is not compared; and
- a sample without the number of codestreams that its entry states. This is
  found when the frame is asked for.

## Bounds

A count is compared with the length of its box before it is used. Tables stay
in the file: they are checked once in time linear in their length, without a
copy, and what is kept for each track, sample entry and edit is bounded by the
bytes that state it. A track whose samples have one size needs no table, so its
sample count may be far above its table bytes, and it costs nothing until the
samples are read.

Finding a sample by index or by time takes time linear in the tables, and by
time also in the edits. Neither depends on the number of samples that the tables
describe. Reading in order takes constant time for each sample, and a frame
takes time linear in the boxes of its sample. Samples may overlap in a file made
to be hostile, so reading every sample of one can take longer than its length
suggests. A caller that reads untrusted files should bound the samples that it
reads.

Decoding a picture copies the header and one codestream at a time, and then has
the bounds of a JP2 file, with `DecodeLimits` for the whole picture.

## Writing

`Mj2Writer` writes a file one call at a time:

| Function | What it does |
|---|---|
| `new` | Starts the file. `Mj2WriteOptions` has the movie's timescale, creation time, matrix and volume |
| `add_video_track`, `add_audio_track` | Add a track, described by `Mj2VideoOptions` or `Mj2AudioOptions`, and return its number |
| `add_video_track_owned` | As `add_video_track`, but with a copy of what the options borrow, so that the writer can outlive it |
| `write_frame` | Adds a frame of codestreams that exist: one, or its two fields |
| `encode_frame` | Encodes a frame with the [general encoder](general-encode.md), as one codestream or as two fields, and adds it |
| `write_audio` | Adds samples of audio, copied as they are |
| `set_edits` | Gives a track an edit list |
| `finish` | Ends the file with the movie box |

A frame lasts for the duration that is given with it, in units of its track's
timescale, and starts when the one before it ends. A track of audio has its
sample rate as its timescale. The first frame of a track gives the size,
components and sampling that every other must have. Frames of one track may be
coded in different ways.

The colour, palette, channels and resolution of a track are those that
[a JP2 file](file-writing.md) may have, and the same code writes and checks
them. It also applies its checks to every codestream, which must be complete and
have nothing after it. Its packets are not decoded. One with extensions of Part 2
is refused, and so is asking `encode_frame` for
[them](part2-encoding.md#refused-by-name).

`encode_frame` divides a frame for a track of two fields. Each component gives
its first line, and every second one after that, to the top field, and the
others to the bottom one. Part 3 6.1 (page 11) says this of the frame's lines
and does not mention those of a component with fewer. The reader puts them
together in the same way. With half of the frame's lines, chroma needs a frame
whose height is 0, 1 or 3 more than a multiple of 4: six lines have three of
chroma, but two fields of three lines have two each. Other heights are refused.

### Where the movie box goes

The movie box is the last of the file, after all of the media. It says how long
each frame is and where, which is known only when the last one has been written.
At the end, it can say that without a change to anything before it. So the file
is what the calls append, in their order, and the caller may write out what each
one appends and forget it. No function needs to go back in the output, and it
may be a pipe.

For the same reason each call that adds media appends a media data box of its
own, whose length is known when it is written. One box for all of the media
would need its length filled in at the end. Part 12 8.1.1 (page 37) allows any
number of these boxes, and 7.3.4 (page 35) asks only that `ftyp` come before
them and before `moov`.

This has two costs. A program that reads the file as it arrives must have all of
it before it can show the first frame. And each call costs 8 bytes for its box
and 4 or 8 for its place in the chunk offsets, so audio is best given in parts
of a second or so rather than a few samples at a time.

The writer keeps no media. It keeps the size and place of each frame, and the
runs of equal durations: at most a few tens of bytes a frame. `encode_frame`
holds one encoded frame at a time.

### Every box that is written

Boxes are in this order, with those of a track repeated for each. Reserved
fields have the values that the text gives them.

| Box | Contents | Text |
|---|---|---|
| `jP  ` | Fixed | Part 3 4.7, page 10 |
| `ftyp` | Brand `mjp2`, minor version 0, and `mjp2` alone in the list | Part 3 clause 5, page 10 |
| `mdat` | One for each call: a frame, as one `jp2c` box for each codestream, or samples of audio | Part 12 8.1.1, page 37; Part 3 6.1, page 11 |
| `moov` | The rest | Part 12 8.2.1, page 39 |
| `mvhd` | Creation time, also as the time of the last change; timescale; the duration of the longest track; rate 1; volume; matrix; and the number for the next track | Part 12 8.2.2, pages 39 and 40 |
| `trak`, `tkhd` | Flags, with the one for a preview the same as that for the movie; times; number; duration; layer; alternate group; volume; matrix; and size, which is that of the frame unless the caller gives another | Part 12 8.3.1 and 8.3.2, pages 41 to 44 |
| `edts`, `elst` | The edits, where there are any | Part 12 8.6.5 and 8.6.6, pages 65 to 68 |
| `mdia`, `mdhd` | Times, timescale, the sum of the samples' durations, and language | Part 12 8.4.1 and 8.4.2, pages 49 and 50 |
| `hdlr` | `vide` or `soun`, with an empty name | Part 12 8.4.3, pages 50 and 51 |
| `minf`, `vmhd` or `smhd` | Graphics mode and its colour, or balance | Part 12 8.4.4, page 51, 12.1.2, page 189, and 12.2.2, page 195; Part 3 4.6, page 10 |
| `dinf`, `dref` | One `url ` entry, which says that the media is in this file | Part 12 8.7.1 and 8.7.2, pages 68 to 71 |
| `stbl`, `stsd` | One sample entry | Part 12 8.5.1 and 8.5.2, pages 52 to 55 |
| `mjp2` | Size, resolution, depth, `jp2h`, and those of `fiel`, `orfo`, `pasp` and `clap` that the options call for | Part 3 6.1, pages 10 to 12; Part 12 12.1.3 and 12.1.4, pages 190 and 191 |
| `raw ` or `twos` | Channels, bits and rate | Part 3 6.1, pages 10 to 12; Part 12 12.2.3, pages 195 to 197 |
| `stts` | The runs of equal durations | Part 12 8.6.1, pages 56 to 58 |
| `stsc` | The runs of chunks with as many samples. A chunk is what one call added | Part 12 8.7.4, page 72 |
| `stsz` | One size, or that of each frame | Part 12 8.7.3, page 71 |
| `stco` or `co64` | Where each chunk is | Part 12 8.7.5, page 73 |

`mvhd`, `tkhd`, `mdhd` and `elst` are of version 1 only where a time or a
duration does not fit in version 0, and `co64` is there only where an offset
does not fit in `stco`. So a file has a longer form only where the shorter one
cannot hold it.

Some values are choices or follow from others:

- The resolution in the sample entry is the default display resolution of the
  options, that of capture where there is no other, and 72 pixels per inch where
  there is neither (Part 12 12.1.3, page 190). It is that of the component with
  the highest resolution (Part 3 6.1, page 11), rounded to the nearest 65536th.
  One that rounds to zero or does not fit is refused.
- The depth says opacity, greyscale or colour, from the channels that the
  options define.
- The graphics mode is the one that Part 3 4.6 (page 10) gives for the opacity
  among the channels. A caller may choose the mode that copies, or, without
  opacity, the one that leaves out a colour. Another choice is refused, since it
  would contradict the channels.
- The name of the compressor is 16 characters after a byte with that number. Part 3
  6.1 gives 15 for the length of the name that it recommends, which would cut
  its last digit off. No reader needs the name.
- The duration of a track without edits is its media's, rounded up to a unit of
  the movie's timescale, so that the end of the last frame is not left out.

### What is not written

These are refused with `Unsupported`:

- audio of other than 8 or 16 bits, which Part 3 does not describe; and
- audio above 65535 samples a second. Part 12 12.2.3 (page 195) calls for a
  newer sample entry there, which a reader made for Part 3 does not know. This
  project's reader takes a file that states such a rate only as the media's
  timescale.

These are refused with `InvalidParameter`, which names the option or argument:

- a timescale, a sample rate, a number of channels, a frame's duration or an
  edit's duration of zero;
- a frame that is not one that its track may have, fields that do not make a
  frame, and a frame that is wider or higher than 65535;
- an edit that starts after the end of its track's media or lasts beyond it, or
  a list that ends with an empty one. `finish` finds these, so that edits may be
  set at any time;
- a file without a track of frames, or with a track that has no samples; and
- any call after `finish`.

A call that fails appends nothing and changes nothing. A caller may leave that
frame out and go on, or put the edits right and call `finish` again.

The writer has no option for these: composition offsets (`ctts`), frames of no
duration, a rate other than 1, codestream prefixes (`jp2x`), profiles (`jp2p`),
the place of chroma samples (`jsub`), more than one sample entry in a track,
metadata boxes, a still image in the same file, or a movie box before the media.

Part 3 6.1 (page 11) describes a frame by the codestream of a JP2 file. HTJ2K is
newer than Part 3, and nothing that this project holds says whether it may be in
an MJ2 file. `write_frame` takes an HTJ2K codestream and `encode_frame` makes
one where its options ask for that, because the pictures are the same however
this is read. A caller that writes for other readers should prefer Part 1
codestreams.

## Evidence

This is implemented from the text. [Another program](#as-read-and-written-by-ffmpeg)
has read files of the writer, and files that it wrote have been read here after
a change that is described below. What it does not check rests on the tests of
this project alone.

The tests in `crates/emuella-j2k-container/src/mj2/tests.rs` build files box by
box and compare every field, offset and time with values worked by hand, the
times of edits among them. They also cut two files at every byte, put hostile
values at every offset of one, state wrong lengths for every box, and state
counts that no table backs.

Those in `crates/emuella-j2k-core/src/mj2/tests.rs` compare pictures with a JP2
file of the same codestream and header: greyscale, sRGB, sYCC whole and with
halved chroma, reordered channels, opacity and a palette. Frames of two fields
are compared with the samples that were split and encoded, for odd and even
heights, both orders and every range of lines of a small frame. Damaged
codestreams, and those that use extensions of Part 2, are compared with the same
in a JP2 file.

Those in `crates/emuella-j2k-core/src/mj2/write/tests.rs` compare a whole file of
frames, audio and edits, byte for byte, with one worked by hand from the text,
and the boxes of each option with their own bytes. They check the choice between
the 32-bit and 64-bit forms at its limits, and resolutions worked by hand. They
then read files with `Mj2Movie`: the frame at each edge of an edit, the bytes of
the audio, and every picture against the samples that were encoded or a JP2 file
of them, for each kind of colour and opacity, a palette, both field orders and
heights from 2 to 12. The last of these show that the reader and the writer
agree, and not that either is right. Each refusal is checked to leave the file
as it would be without the call.

Those in `crates/emuella-j2k-core/src/mj2/two_field_tests.rs` are for the coding
of two fields: Part 1 blocks, HT cleanup passes, HT refinement passes, and both
kinds of block in one codestream, each reversible and quantised, at 8, 10, 12 and
16 bits, with opacity, and with a palette of 12 bits. A frame must have the lines
of two still files made of its fields. Without quantisation it must also have the
samples that were encoded. A clean aperture larger than the frame must be
reported as it was written and change no picture.

Two fuzz targets are in the codestream fuzz workspace:

- `mj2_read` takes any bytes as a file. Of a file that is read, it takes the
  samples in turn and one by one, compares `sample_at` with a second account of
  the rules above that goes through every edit and sample, and decodes the first
  frames whole, by field and in part. A frame must be its two fields put
  together, or what a JP2 file of its codestream gives.
- `mj2_write_round_trip` writes up to four tracks of frames and audio with
  options, durations and edits of its input's choosing. It reads the file back
  and compares all of them with what was written. Then it damages a few bytes and
  does as `mj2_read` does.

### As read and written by FFmpeg

As a check from outside, not kept in the repository, FFmpeg 9.0.2 was tried in
both directions. It never set what a result should be: where the two differ, the
text decides.

It read 223 files of the writer:

| Files | What was compared | Result |
|---|---|---|
| 196 of whole frames: greyscale, sRGB, sRGB with opacity, and sYCC whole and with halved chroma, at 8, 10, 12 and 16 bits; and a palette | Each sample of each component. All but the four with a palette are in pairs, reversible and quantised. Half of the files have HT blocks alone, with and without refinement passes, and a quarter have both kinds of block | The samples that were encoded, or within 4 of them where quantised |
| 12 of two fields, both orders, odd and even heights | The order of the fields, and the samples of the first field | The same |
| 8 with audio: both encodings, 8 and 16 bits, one and two channels, one and two audio tracks | Format, rate, channels and bytes | The same, except that it takes 16-bit offset binary for two's complement |
| 7 of frames with different durations, 6 of them with edits | When each picture is shown. For the one without edits, also the size, place and duration of each sample and the shape of a pixel | The same, but for two kinds of edit |

The two kinds of edit are these. Where an edit starts inside a sample, FFmpeg
leaves that sample out and starts with the next, and here the rest of it is
shown. FFmpeg also plays an edit that holds one picture, as if its rate were 1.
Part 12 8.6.6 (pages 65 to 68) is followed here in both.

FFmpeg does not write MJ2 files. It writes QuickTime files with `mjp2` sample
entries, which are refused here: they have no signature box, and the entry has no
JP2 Header box. So a private script changed these before they were read. It added
both boxes, set the depth, and moved the offsets of the media by as much as the
file grew. For files with two fields it also set the height, for which FFmpeg
had put that of one field. The header box was made from FFmpeg's own, whose
precision is one too high and which does not describe opacity. Durations, edits,
the order of the fields and the tables of samples stayed as FFmpeg wrote them:

- 84 files that it encoded gave the samples that went in where reversible, and
  its own decoding within 1 where not. They are greyscale and sRGB, each with
  and without opacity, and sYCC with whole and halved chroma, of 8 to 16 bits,
  with one tile or several. For greyscale with opacity, which its header box
  calls sYCC, the script also put the colour right.
- When asked for SOP markers, it wrote damaged packet headers after them: on one
  thread in every file, from the second frame on; on its usual number of
  threads, in a few files. The markers themselves are right. Such a file is an
  error here, and OpenJPEG 2.5.4 complains of the same frames and not of the
  first. The 84 files have no SOP markers.
- 7 files with durations and edits of its own gave the same time for each
  picture as FFmpeg does, except the one with an edit that starts inside a
  sample. That differs as above.
- 27 files that it copied from ours, track by track, gave the same pictures,
  both fields of each frame among them, and the same field order. The times of
  the copies agree with FFmpeg's. It rewrote signed 8-bit audio in a format of
  QuickTime, which is listed here as another kind of track.

These say little or nothing about the following, which stay checked by this
project alone:

- FFmpeg decodes only the first codestream of a sample with two. So it is no
  check of the second field, of which lines a field has, or of how the two are
  put together. It is a check of what the order in `fiel` is called.
- It returns the numbers of a palette's entries, and ignores the colour space of
  the sample entry. It cannot say whether that box is used as it should be.
- No program that supports Part 3 itself has been tried.
