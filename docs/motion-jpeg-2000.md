# Motion JPEG 2000

`emuella_j2k_container::mj2` reads the structure of a Motion JPEG 2000 (MJ2)
file: its tracks, their timing, and the codestreams of each frame, found by
index and borrowed from the file. It decodes no pictures and no audio, does not
apply edit lists, and writes nothing. The facade does not offer it yet.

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
| `raw `, `twos` | Part 3 6.1, pages 10 to 12; Part 12 12.2.3, pages 195 to 197 | Channels, sample size and rate | Part 12 now has a second layout, for version 1 of `stsd`, which is refused. It also has the `srat` box, for a rate that the entry's own field cannot hold. That box is skipped, so the rate reported is the field's. Sample times use the media timescale and do not depend on it. |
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

`Movie::read` takes the bytes of a whole file. `Movie` and `Track` hold the
fields of the headers. Fixed-point numbers stay as stored, and a duration that
the file says is not known is `None`.

`Track::frame(index)` returns a `Frame` with one `Codestream`, or with two where
the sample entry says that a sample has two fields. Each is a `prefix` from the
sample entry and a `body` from the sample, both borrowed. The codestream is one
followed by the other. The prefix is empty in a file without a `jp2x` box, and
`body` is then the codestream whole.

`Track::sample(index)` returns the sample's bytes, offset, sample entry,
decoding time, duration and composition time, in units of the media's timescale
and before any edit. It serves audio also. `frames`, `samples` and their
`_from` forms read on in order.

A disabled track is reported with `enabled` false. Part 12 treats it as if it
were not there (8.3.2, page 43), and that is left to the caller.

A file may hold tracks that MJ2 readers need not support (Part 3 4.4, page 8).
A track with another handler, or with no sample entry of a format in the table
above, is listed as `Media::Other` and does not stop the file from being read.
Its sample tables, data references and edits are not looked at. Asking for its
samples is refused by the name of its format or handler.

## What is refused

These are `ContainerError::Unsupported`, and name the box or format:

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

These are errors in the file, `ContainerError::InvalidBox` or `TruncatedInput`:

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

Part 3 also requires the depth and the resolutions to agree with the JP2 Header
box, and both to agree with the codestreams (6.1, page 11). The reader does not
check those.

## Bounds

A count is compared with the length of its box before it is used. Tables stay
in the file: they are checked once in time linear in their length, without a
copy, and what is kept for each track, sample entry and edit is bounded by the
bytes that state it. A track whose samples have one size needs no table, so its
sample count may be far above its table bytes, and it costs nothing until the
samples are read.

Finding a sample by index takes time linear in the tables. Reading in order
takes constant time for each sample, and a frame takes time linear in the boxes
of its sample. Samples may overlap in a file made to be hostile, so reading
every sample of one can take longer than its length suggests. A caller that
reads untrusted files should bound the samples that it reads.

## Evidence

This is implemented from the text and self-checked: no other program has read
the test files, and no file from another writer has been tried. The tests in
`crates/emuella-j2k-container/src/mj2/tests.rs` build files box by box and
compare every field, offset and time with values worked by hand. They also cut
two files at every byte, put hostile values at every offset of one, state wrong
lengths for every box, and state counts that no table backs.
