# Command line

`emuella-j2k` is the command-line program of the `emuella-j2k-cli` package. It
has five commands for a person or a script:

| Command | Does |
|---|---|
| [`info`](#info) | Tells what a JPEG 2000 or HTJ2K file holds, as text or JSON |
| [`decode`](#decode) | Writes a PNM, PGX or PNG picture, or sound, from one |
| [`encode`](#encode) | Writes a codestream, or a JP2, JPH, JPX or MJ2 file, from PNM, PGX or PNG pictures |
| [`serve`](#serve) | Offers images to JPIP clients over HTTP |
| [`fetch`](#fetch) | Gets an image, or a part of one, from a JPIP server |

From a source checkout, run them as

```sh
cargo run --release -p emuella-j2k-cli -- encode image.png image.jp2
cargo run --release -p emuella-j2k-cli -- info image.jp2
cargo run --release -p emuella-j2k-cli -- decode image.jp2 image.png
```

`info` and `decode` take a raw J2K or HTJ2K codestream, or a JP2 or JPH file, and
need the [profiles](supported-profiles.md) that the library decodes. No command
reads a file of more than 4 GiB.

They also read [JPX files](#jpx-files) and [Motion JPEG 2000
files](#motion-jpeg-2000-files), when an option asks for that, and `encode`
writes JPX files of [several pictures](#several-pictures) and
[movies](#movies).

`--help` lists the options of a command. An option takes its value as the next
argument or after `=`, and may come before or after the paths. It is given once,
unless its description says that it may be repeated. `--` ends the options, so
that a name may start with a hyphen.

`decode` and `encode` print nothing when they succeed, except the
[warnings](#broken-rules) of a JPX file that breaks rules. `serve` and `fetch`
tell how they go on standard error, for people: a script should not depend on
the words. A command that fails writes one message to standard error, after any
warnings or progress, writes nothing to standard output, and exits with status 2.
One that a signal ends has the status that the system gives for that, also when it
first [removes what it wrote](#commands-that-are-interrupted).

The other commands, `inspect`, `compare-pgx`, `measure-pgx`, `measure-jpx`,
`compare-rendered-tiff-rgb` and `compare-component-pgm`, serve the project's own
measurements and are described with [testing](testing.md). Their output may
change, so a script should not use them.

## `info`

```text
emuella-j2k info [--json] INPUT
emuella-j2k info --jpx [--json] [--max-boxes N] INPUT
emuella-j2k info --mj2 [--track ID] [--json] INPUT
```

`info` reads headers and boxes, and never decodes a sample. It tells the size,
the components and their coding, the tiles and layers, what a container adds, and
what `decode` gives of the whole image, as far as the headers tell: a rendered
picture, the components, both or neither. The coding is that of the main header,
which a tile may override for itself.

Control characters in text that comes from the file are escaped, so a file
cannot drive the terminal.

`--jpx` describes a [JPX file](#jpx-files) instead, and `--mj2` a [Motion JPEG
2000 file](#motion-jpeg-2000-files), each with members of its own.

`--json` writes one JSON object, with the same members for every other input. A
member that does not apply is `null`, or an empty array. Members may be added in later
versions, so a reader should pass over those it does not know.

| Member | Value |
|---|---|
| `format` | `jp2`, `jph`, `j2k` or `htj2k` |
| `bytes` | Size of the input |
| `decodes` | Whether `decode` gives the image `rendered`, and as `components` with `--components all`; `rendered_error` and `components_error` say why not. `needs_icc_intent` is true when only `--icc-intent` lets it be rendered |
| `image` | `width`, `height`, number of `components` and `color_model` |
| `components` | For each component: its `index`; the `width`, `height`, `x_origin` and `y_origin` of its own grid; its `horizontal_separation` and `vertical_separation` on the reference grid; `precision` in bits and `signed`; `decomposition_levels`, `transform`, `code_block_width` and `code_block_height` |
| `codestream` | `kind` (`j2k` or `htj2k`), `tile_width`, `tile_height`, `tile_origin_x`, `tile_origin_y`, `layers`, `progression`, `component_transform` and `part2_extensions`, the names of the ISO/IEC 15444-2 extensions in use |
| `container` | `brand`, `compatible_brands`, number of `codestreams`, `color`, and `capture_resolution` and `display_resolution`, each in points a metre: a numerator, a denominator and a power of ten for each direction, as stored |
| `metadata` | For each XML, UUID, UUID Info and Intellectual Property box: `place` (`file` or `jp2_header`), `kind`, and its `bytes`, or its `ids` and `url` |
| `metadata_error` | Why the boxes could not be read; `metadata` is then `null` |
| `icc_profiles` | For each ICC profile in a Colour Specification box: `specification`, the number of the box among those of its kind, from 0, which [`decode --icc-profile`](#icc-profiles) takes; `method`, `restricted_icc` or `any_icc`; and its `bytes` |
| `icc_profiles_error` | Why the profiles could not be read; `icc_profiles` is then `null` |

`color` is `grayscale`, `srgb`, `sycc`, `restricted_icc_profile`,
`any_icc_profile`, `enumerated_N` for another enumerated colour space or
`method_N` for another method. `method_5` is [colour code
points](colour-code-points.md) of Rec. ITU-T H.273. The coding members are `null` for a codestream
with ISO/IEC 15444-2 extensions. The components are then those that it decodes
to, and none when this version does not decode it.

## `decode`

```text
emuella-j2k decode [options] INPUT OUTPUT
```

`decode` writes one picture, or for PGX one file for each component. It takes a
codestream, a layer or pictures of a [JPX file](#jpx-files) with `--codestream`,
`--layer` or `--frame`, and frames or sound of a [Motion JPEG 2000
file](#motion-jpeg-2000-files) with `--track`.

### Rendering

Without `--components`, `decode` renders the colours that the file describes: it
applies its palette and channel definitions, and converts its colour space, to
greyscale or sRGB, with opacity where the file has any. This is the
[rendered decode](jp2-presentation.md) of the library, with its limits.

`--components` writes components as they are stored, before any palette or
colour conversion. `all` takes every component, and a list such as `0` or `2,1,0`
takes some, in that order. One component is then written as greyscale and three
as red, green and blue, whatever they are.

When rendering is unsupported, `decode` may suggest `--components all` if the
stored components fit the requested window, limits and output format. For
example, components with different grids can go to separate PGX files. The
hint relies on the headers and cannot guarantee that the packets are intact.

A file whose colour is given by an ICC profile of the restricted kind is rendered
through it. Any other profile needs `--icc-intent`, which chooses the rendering
intent: `perceptual`, `relative`, `saturation` or `absolute`.
`--black-point-compensation` may be added. Neither goes with `--components`. See
[any ICC profile](jp2-presentation.md#any-icc-profile).

### ICC profiles

```text
emuella-j2k decode --icc-profile N [--force] INPUT OUTPUT
```

`--icc-profile N` writes an ICC profile of a JP2 or JPH file to OUTPUT, in place
of a picture. The bytes are those of the file, and nothing checks or changes them,
so a damaged profile is written as it is. N is the number of its Colour
Specification box, from 0, as `info` lists it. A file has the colour that box 0
says, and the numbers count boxes without a profile too.

It fails, and writes nothing, for a file without a profile, or without one in box
N, for a file whose boxes are damaged, for a raw codestream, and for a JPX file
that is not a JP2 file too. So it does past the default limits of the library, which
are 65,536 profiles and 256 MiB of them. No other option but `--force` goes with it.

### Selection

These options take a part of the picture, or of its components with
`--components`. A region or a tile holds the samples that it has in the whole
picture, and only what it needs is decoded.

- `--region X,Y,WIDTH,HEIGHT` takes a rectangle of the image, counted in samples
  of the full-size image from its top left corner.
- `--tile X,Y` takes one tile by its column and row, counted from 0. It does not
  go with `--region`.
- `--reduce N` leaves out the N finest decomposition levels, each of which halves
  the width and height, to within a sample. `info` tells how many there are.
- `--layers N` uses the first N quality layers.

A picture with a palette holds numbers of colours rather than colours. At a lower
resolution, or from fewer layers, those numbers can name colours that have
nothing to do with the picture, or none, which is refused. See
[parts of an image](jp2-presentation.md#parts-of-an-image).

### Formats

The name of OUTPUT chooses the format, unless `--format pnm`, `pgx` or `png`
does.

| Format | Names | Holds | Samples |
|---|---|---|---|
| PNM | `.pgm`, `.ppm`, `.pnm` | One component (`P5`) or three (`P6`) | Unsigned, 1 to 16 bits, the same for all three. Values are not scaled: the header's largest value tells the precision |
| PNG | `.png` | Greyscale, RGB, or RGB with opacity | Unsigned, 1 to 16 bits |
| PGX | `.pgx` | One component | Signed or unsigned, 1 to 32 bits, as they are |

PNG has only samples of 1, 2, 4, 8 and 16 bits, and colour only of 8 and 16. A
sample of another precision is scaled to the next of these, and the `sBIT` chunk
records its precision; shifting the stored sample right gives the original.
Rendered pictures of JP2 and JPH files carry the `sRGB` chunk.

PGX is the format of ISO/IEC 15444-4:2024 B.2.6. Several components go to
`NAME_0.pgx`, `NAME_1.pgx` and so on, by their numbers in the codestream, or by
their place in a rendered picture. PGX is the only format for components that
differ in size, for signed samples and for samples of more than 16 bits.

A picture that a format cannot hold is refused before any file is opened.

### Limits

`--max-output-samples N` refuses an image of more samples before its storage is
taken, and is worth setting for files that others supply. Without it, the limit
is 268,435,456 samples. `--max-threads N` bounds the threads of a program that
was built with the `parallel` feature.

## JPX files

A [JPX file](jpx.md) can hold several codestreams, compositing layers that show
them, and pictures that the layers make together, one after another.

```sh
emuella-j2k info --jpx slides.jpx
emuella-j2k decode --layer 2 slides.jpx layer.png
emuella-j2k decode --frame 0 slides.jpx first.png
emuella-j2k decode --frame all slides.jpx picture.png  # picture_0.png and so on
```

A JPX file can be a JP2 file too. Without one of these options it is read as that
JP2 file: `info` and `decode` give its first image, and do not say which rules of
JPX it breaks. Ask for the JPX file to be told. `decode` gives only the components
of that image, with `--components`, when the file has several codestreams. A
picture of such a file, and a file that is a JPX file alone, are refused without
these options, and the message names them. It does not when they would not help,
as when a file goes beyond a limit.

### Broken rules

A file can [break some rules](jpx.md#departures) and still be read. `info --jpx`
and `decode` write a line to standard error for each rule that it breaks, and exit
with status 0 when nothing else is wrong:

```text
emuella-j2k: warning: slides.jpx breaks M.8 of ISO/IEC 15444-2: the minor version of the File Type box is not 1, at byte 12
```

A line that ends in `leaves its pictures in doubt, so none is given` tells of a
break after which nobody can say what the pictures are. `info` still describes
such a file, and `decode` refuses it.

### What `info --jpx` tells

It describes the file, every codestream and every layer, as they are after the
defaults of the file are filled in, and the composition, the layer extensions and
the metadata. It decodes nothing.

| Member of `--json` | Value |
|---|---|
| `format`, `bytes` | `jpx` and the size of the input |
| `brand`, `minor_version`, `compatible_brands` | Those of the File Type box |
| `departures` | For each rule that the file breaks: `rule`, `clause`, `message`, `offset`, and in `doubt` where the first box is that leaves a picture in doubt |
| `requirements` | `fully_understand`, `display`, and the `standard` and `vendor` features with their masks |
| `data_references` | The other files that fragments are in. None is ever opened |
| `top_level_codestreams`, `layer_count`, `presentation_threads` | How many there are. The first is without the codestreams of extensions, and the second with their layers |
| `codestreams` | For each: `index`, the `offset` and `length`, or `fragments`, the `image_header`, `component_formats`, `palette` and `component_mapping` |
| `layers` | For each: `index`, `codestreams`, `color_specifications`, `channel_definitions`, `opacity`, `registration`, `resolution` and `pixel_formats` |
| `composition` | `width`, `height`, `repeats` and `instruction_sets`, each with its `repeats`, `tick` in milliseconds and `instructions` |
| `extensions` | For each layer extension: its `repetitions`, `groups`, `threads`, `frames` and `start`, and the codestreams and layers of its first repetition |
| `metadata` | For each box: its `place`, its `parent` as an index of the list, its `type` and `kind`, and its `text`, `numbers`, `id` or size in `bytes` |

A mask is a string such as `"0x8000"`, since JSON readers can round a number of 64
bits. Of ICC profiles, parameters and other contents of boxes `info` gives only the
size. The numbers in the metadata of an extension are as they are in the file, and
hold for its first repetition. A file of a few bytes can describe millions of
items, so `info` refuses one with more than 1,048,576 of them.

### Decoding from one

These options do not go together, and count from 0.

- `--codestream N` takes one codestream, joined when it is in fragments, as if it
  were a raw one in a file of its own. Every other option goes with it, such as
  `--components` and `--region`. The palette, the channels and the colour of the
  file are not applied.
- `--layer N` renders one layer with its colours and opacity.
- `--frame N` writes one picture. The pictures before it are made first, since it
  can depend on them. `--frame all` writes each to a file of its own, `NAME_0.png`,
  `NAME_1.png` and so on: all of them, or none when one fails. It refuses more
  than 65,536, as a composition can go on without end.

`--thread N`, with `--frame`, takes the pictures of a [presentation
thread](jpx.md#presentation-threads), from 1, that layer extensions add. Thread 0,
the composition of the file itself, is the default.

A layer or a picture is always rendered whole, so `--components`, `--region`,
`--tile`, `--reduce` and `--layers` do not go with `--layer` and `--frame`. The ICC
options do. A picture has red, green, blue and opacity, which PNG holds, and PGX in
four files; it is refused for PNM. How long each is shown is not written:
`info --jpx` gives the instructions.

`--max-output-samples` bounds each layer and each picture. `--max-boxes N`, which
`info --jpx` takes as well, refuses a file of more boxes; without it, the limit is
65,536. The other limits are the library's defaults.

## Motion JPEG 2000 files

A [Motion JPEG 2000 file](motion-jpeg-2000.md) has tracks, of frames or of
uncompressed sound. A track has a number, which `info` tells, and its frames are
counted from 0.

```sh
emuella-j2k info --mj2 film.mj2
emuella-j2k decode --track 1 --frame 0 film.mj2 first.png
emuella-j2k decode --track 1 --time 12.5 film.mj2 shown.png
emuella-j2k decode --track 1 --frame all film.mj2 frame.png  # frame_0.png and so on
emuella-j2k decode --track 2 film.mj2 sound.raw
```

The file is read whole. Without `--mj2` or `--track` it is refused, and the
message names them, unless it is a JP2 file as well, which is then read as that.

### What `info --mj2` tells

It describes the movie and its tracks, or the one track of `--track ID`, and
decodes nothing. It does not look into the codestreams.

| Member of `--json` | Value |
|---|---|
| `format`, `bytes`, `compatible_brands` | `mj2`, the size of the input, and the brands of the File Type box |
| `timescale`, `duration` | How many units a second has, and the length of the movie in them. A `duration` of `null` is one that the file does not tell |
| `creation_time`, `modification_time` | Seconds from the start of 1904 |
| `rate`, `volume`, `matrix` | As stored: units of 1/65536, of 1/256, and the six numbers a, b, c, d, tx and ty in units of 1/65536 |
| `tracks` | For each: its `id`; whether it is `enabled`, `in_movie` and `in_preview`; its dates, `volume` and `matrix`; its `duration` in units of the movie; `layer` and `alternate_group`; the `width` and `height` to show it at, in units of 1/65536, or with `size_is_aspect_ratio` their ratio; its `language` and `handler`; and the members below |
| `edits` | Which part of the track the movie shows: for each its `duration` in units of the movie, its `content`, which is `empty`, `media`, `dwell` or `other`, and its `time` in units of the track |
| `timescale`, `media_duration`, `sample_count`, `sample_duration` of a track | The units of a second in the track, its length in them as stated, how many samples it has, and how long they last together. The last two are `null` for a track that is neither video nor audio |
| `media` | `kind` is `video`, with the `graphics_mode`, its `graphics_mode_code` and `opcolor`; `audio`, with the `balance`; or `other`, with the `formats` |
| `descriptions` of `media` | For frames: `width`, `height`, `components`, `depth`, `horizontal_resolution` and `vertical_resolution`, `jp2_header_bytes`, `fields`, `original_format`, `profiles`, `prefix_bytes`, `subsampling`, `pixel_aspect_ratio` and `clean_aperture`. For sound: `channels`, `bits_per_sample`, `sample_rate` in units of 1/65536, and `sampling_rate` where a box of its own tells it. For either its `format`, which stands alone when it is not read |

### Decoding from one

`--track ID` chooses the track.

- `--frame N` writes one frame. `--frame all` writes each to a file of its own,
  `NAME_0.png`, `NAME_1.png` and so on: all of them, or none when one fails. It
  refuses a track of more than 65,536.
- `--time SECONDS` writes the frame that the movie shows at that time, counted
  from its start and by its edits. SECONDS is a whole number, has up to nine
  decimals, or is a fraction such as `1001/24000`; nothing is rounded. A time at
  which the track shows nothing is refused.
- `--field first`, `second`, `top` or `bottom` takes one field of a frame that
  has two: by its place in the file, or by its lines.

The options of [rendering](#rendering), [selection](#selection),
[formats](#formats) and [limits](#limits) go with a frame, as they do with a JP2
file. `--max-output-samples` bounds each frame.

Without `--frame` and `--time`, `decode` writes the sound of an audio track. It
goes to OUTPUT as the file holds it, whatever OUTPUT's name, without a header and
without its edits: the values of the channels in turn, in the format, the
channels, the bits and the rate that `info` tells. In `twos` they are signed and
have the most significant byte first; in `raw ` they are unsigned.

## `encode`

```text
emuella-j2k encode [options] INPUT... OUTPUT
```

`encode` writes one picture through the library's [general
encoder](general-encode.md), or [several](#several-pictures) to a JPX file.
Without options it loses nothing: `decode` gives back the samples of the picture.
The options choose the same parameters as the library, whose page tells which
combinations it takes. The others are refused.

### Inputs

The first bytes of an input tell its format, whatever its name.

| Format | Is read as |
|---|---|
| PNM | One greyscale component (`P1`, `P2`, `P4`, `P5`) or red, green and blue (`P3`, `P6`). The largest value must be one less than a power of two, from 1 to 65535, and gives the precision. Black in a bitmap is 0 |
| PNG | Greyscale or RGB of 1 to 16 bits, with an opacity component where the file has an alpha channel or a transparent colour. A palette is turned into the colours that it stands for |
| PGX | One component, signed or unsigned, of 1 to 27 bits. Several files are the components of one image, in the order given |

A file that is damaged, cut short or, for PNM and PGX, followed by more is
refused. Of an animated PNG the still image is read.

A PNG file has samples of 1, 2, 4, 8 or 16 bits, and may say in its `sBIT` chunk
that fewer of them count. `--significant-bits` keeps only those, which undoes the
scaling that `decode` does for a picture of 12 bits, say. `--palette keep` writes
the palette of a PNG file to the JP2 or JPH file, and its indices as the only
component. Such a component should be coded without loss, since an index that is a
little off names another colour altogether.

The size, precision and colour of a PNG file are kept. Its text, times, physical
size and Exif data are not; [`--xml` and the like](#files) add what a file is
to carry.

### Formats

The name of OUTPUT chooses the format, unless `--format j2k`, `jhc`, `jp2`, `jph`
or `jpx` does.

| Format | Names | Holds |
|---|---|---|
| `j2k` | `.j2k`, `.j2c`, `.jpc` | A raw codestream |
| `jhc` | `.jhc` | A raw codestream, of high-throughput code-blocks unless `--coder` says otherwise |
| `jp2` | `.jp2` | A JP2 file, which only takes classic code-blocks |
| `jph` | `.jph` | A JPH file, which takes a codestream with high-throughput code-blocks, the default there |
| `jpx` | `.jpx` | A JPX file of [several pictures](#several-pictures), or of one, with code-blocks of any kind, classic by default |
| `mj2` | `.mj2`, `.mjp2` | A Motion JPEG 2000 file, whose [frames](#movies) the inputs are, with code-blocks of any kind, classic by default |

A raw codestream has no place for a colour space, for opacity as such or for
metadata, so the options of [files](#files) are refused for one. The components
are written all the same.

### Quality

`--reversible`, the default, uses the 5-3 wavelet, which loses nothing when all
of it is kept. `--step SIZE` uses the 9-7 wavelet and quantises it. SIZE is the
step of the finest level in sample values: 1 is coarse for 8 bits, and 0.0625
fine. The steps of coarser levels follow from it, each half the size of the one
before. The step that is written is that of the lowest sub-band, the nearest there
is: `--step 0.5` for 8 bits and 5 levels writes `13:0`. A size that no such step
reaches is refused. Two options give steps as the
codestream writes them, an exponent and a mantissa: `--derived-step E:M` for the
lowest sub-band, from which the others follow, and `--steps E:M,...` for every
sub-band, from the lowest resolution up and in the order HL, LH, HH.

`--step` and `--derived-step` both write derived quantisation, that of the lowest
sub-band alone, which some decoders do not take, [OpenJPH among
them](general-encode.md#independent-readers). `--steps` writes a step for each
sub-band, which OpenJPH does take. That was tried on high-throughput codestreams
alone.

One of these options makes quality layers, each of which a decoder can stop
after. Each has one value for every layer, and a value says what the layers up
to its own hold together, so the values never fall. The last limits the whole.

- `--rate BITS,...` allows so many bits for each sample of every component, with
  up to three decimals. One bit a sample is three bits a pixel in RGB.
- `--bytes N,...` allows so many bytes.
- `--psnr DB,...` aims at such a peak signal-to-noise ratio in decibels, with up
  to three decimals. The ratio is the encoder's
  [estimate](general-encode.md#layers-of-a-target-quality) and not a promise: a
  decoded picture can fall short of it, very smooth ones by several decibels.
  Where the number matters, decode the file and measure it.
- `--passes N,...` takes so many coding passes of each code-block.

`all` as the last value of any but `--rate` keeps everything that quantisation
left. For a target to be met well, let `--step` be finer than it needs.

### Coding

These options hold for every component, or, after `--component N`, for component
N alone, counted from 0. A component starts from what the others have.

| Option | Without it |
|---|---|
| `--levels N`, 0 to 32 wavelet decompositions | 5 |
| `--code-block WxH`, powers of two from 4 to 1024, of at most 4096 samples | `64x64` |
| `--coder classic`, `high-throughput` or `mixed`, which takes the shorter for each code-block | As the format says |
| `--ht-passes cleanup` or `refinement`, for high-throughput and mixed coders | `cleanup` |
| `--style LIST`, of `bypass`, `reset`, `terminate`, `causal`, `predictable` and `segmentation` | None |
| `--precincts WxH,...`, powers of two: one size, or one for each resolution from the lowest | The largest |
| `--guard-bits N`, 0 to 7 | What the samples need |

An image-wide `--ht-passes` requires an image-wide high-throughput or mixed
coder. If only component 1 uses mixed coding, put both options in its scope.

```sh
emuella-j2k encode --component-transform off --component 1 --coder mixed \
  --ht-passes refinement in.ppm out.j2k
```

The quantisation options of [quality](#quality) may differ by component too, and
so may a [region of interest](general-encode.md#region-of-interest), a part that
is coded before the rest: whatever cuts the codestream short, or a small quality
layer, then leaves that part the better. `--roi X,Y,WIDTH,HEIGHT` is a rectangle
in columns and rows of the component's own samples, and `--roi-mask FILE` marks
those that are not 0 in a PNM, PGX or PNG picture of one component and of the
same size. `--roi none` leaves out one component where the others have a region.
With a component transform a region should be that of all three. It takes as many
bit-planes again, so samples of more than 11 or 12 bits may be refused.

### Image, tiles and packets

| Option | Meaning |
|---|---|
| `--separation HxV,...` | Grid points from one sample to the next, for each component: `1x1,2x2,2x2` for 4:2:0 |
| `--image-size WxH` | Size on the reference grid, which is otherwise that of a component with a separation of `1x1` |
| `--origin X,Y` | Where the image starts on the reference grid |
| `--tile-size WxH`, `--tile-origin X,Y` | Tiles, in place of one that holds the image |
| `--tile-parts resolution` or `component` | Divide each tile where a new one starts |
| `--component-transform on` or `off` | Turn the first three components from red, green and blue into luminance and chrominance. On when they are known to be those colours and are coded alike |
| `--progression ORDER` | `lrcp`, the default, `rlcp`, `rpcl`, `pcrl` or `cprl` |
| `--volume ORDER[,resolutions=A-B][,components=A-B][,layers=N]` | Part of the packets, in an order of its own; repeated until all of them are covered. Both ends of a range are in it, and `layers=N` takes the first N |
| `--tile-volume TILE:VOLUME` | The same for one tile, counted from 0 |
| `--profile cinema2k` or `cinema4k`, with `--frame-rate N[/M]` | Keep to a [digital cinema profile](general-encode.md#digital-cinema-profiles) and its limits for a frame. The other options must ask for what it allows |

`--sop` and `--eph` mark packets and the ends of their headers, `--tlm` and
`--plt` list the lengths of tile-parts and packets, and `--packet-headers main`
or `tile-parts` gathers the packet headers there. `--comment TEXT` adds text of
the characters of ISO/IEC 8859-15 and `--comment-file FILE` binary data; both may
be repeated.

### Files

A JP2, JPH, JPX or Motion JPEG 2000 file says what the components mean:

- `--color` is `grayscale`, `srgb`, `sycc`, `icc` for an ICC profile of the
  restricted kind, `any-icc` in a JPH or JPX file, or `unspecified` in a JPH file
  only. PNM and PNG files have a colour without it: their ICC profile, or else
  greyscale or sRGB. It is needed for PGX files, and for a PNG file that names a
  colour space other than sRGB without a profile. It names the colours and never
  converts them.
- `--icc-profile FILE` gives the profile of `icc`, which it chooses by itself,
  or of `any-icc`. A picture of more channels than the profile has
  colours needs `--channels`.
- `--channels N=KIND[:OF],...` defines channel N, counted from 0, as `color:C`
  with C from 1, `opacity`, `premultiplied-opacity`, `application` or
  `unspecified`. Opacity is of the whole image, or `:C` of one colour. The
  opacity of a PNG file is defined without it.

These add what the file carries. All but the resolutions may be repeated, and
the boxes are written in the order of the options.

- `--capture-resolution` and `--display-resolution` take `300dpi`, or samples a
  metre as `N[/D][eEXPONENT]`; and two of them, for `HORIZONTAL,VERTICAL`, when
  they differ.
- `--xml FILE` and `--intellectual-property FILE` add their contents as they are.
- `--uuid UUID=FILE` adds the data of a UUID, and `--uuid-info UUID,...=URL` tells
  where UUIDs are explained, though not in a JPX file.

A codestream that exists already cannot be put into a JP2 or JPH file here, nor
can a palette of other colours be made. The [library](file-writing.md) does more.

### Extensions of Part 2

These options use the extensions of ISO/IEC 15444-2 that the library [can
write](part2-encoding.md), whose page says what each does and which combinations
are refused. Many readers do not know them. They go into a raw codestream or a
[JPX file](#several-pictures), and a JP2, JPH or Motion JPEG 2000 file is refused
them. Without them nothing of Part 2 is written.

| Option | Meaning |
|---|---|
| `--bypass-start N` | With `--style bypass`, write raw bits from the bit-plane N on, 2 to 4, in place of the fifth |
| `--dc-offsets TYPE:N,...` | What a decoder adds to each component in place of the usual level shift. TYPE is `unsigned-8`, `signed-16`, `float-32` or `float-64` |
| `--deadzone N` or `N,...` | Quantise to zero what is below 1 - N/32768 steps. N is from -32768 to 32767, one for every sub-band or one for each |
| `--trellis on` or `off` | Choose the quantiser indices that give the least error together |
| `--point-transform WHAT` | Code other values than the samples: `sign-magnitude`, or `gamma:E,S,T,A,B:BITS` with the five numbers of the codestream's curve and the bits of what is coded. `none` leaves out one component |
| `--part2 FILE` | Everything that FILE asks for |

`--deadzone`, `--trellis` and `--point-transform` are [options of a
component](#coding) and can follow `--component N`. With a point transform the
size of `--step` is in the values that are coded.

FILE is a text of settings, each a name with its values after it. Blanks, commas
and ends of lines part them, and `#` begins a comment. All that the options above
ask for can be asked for here instead, and some things only here:

```text
# What a decoder makes of the three components of the codestream.
stage
  collection inputs 0 1 2 outputs 0 1 2
    array float-64
      0.6  0.8  0
     -0.8  0.6  0
      0    0    1
    offsets signed-16 100 120 140

# Of every component of the codestream.
splits both both both
depths 1 2
trellis on

# Of the component 2 alone.
component 2
  trellis off
```

```sh
emuella-j2k encode --levels 3 --step 0.5 --part2 settings.txt photo.png photo.j2k
```

| Setting | Values |
|---|---|
| `component` | The number of a component, from 0. The settings of a component after it are of that one alone |
| `bypass-start`, `trellis` | As the options have them |
| `dc-offsets` | The type, and an offset for each component |
| `deadzone` | One number, or one for each sub-band |
| `point-transform` | `none`; `sign-magnitude`; `gamma` with five numbers and the bits; or `table`, and after it the settings of a table |
| `splits` | The first split of each level from the finest on: `both`, `horizontal` or `vertical`. After it may stand `depths`, with numbers from 1 to 3, and `structure`, with the splits below the first ones, where `none` is one too |
| `kernel` | `none`; or `reversible` or `irreversible`, and after it the settings of a kernel |
| `stage` | Nothing. After it stand the collections of a component stage. A decoder runs the stages in the order given |

| After | Setting | Values |
|---|---|---|
| `table` | `values` | What the decoder makes of coded values an equal distance apart. Needed |
| | `precision` | The bits of those values. Needed |
| | `coded-bits`, `coded-signed` | The bits of what is coded, which is needed, and that it has a sign |
| | `range` | Where the first and the last value lie, if not at 0 and 4294967295, the ends of what is coded |
| `reversible` | `step` | An exponent, a residue and the coefficients, for each lifting step |
| `irreversible` | `step` | The coefficients, for each lifting step |
| | `scale` | The factor K. Needed |
| Either kernel | `starts-odd` | Nothing. The decoder's last step changes the samples at odd positions |
| `stage` | `collection` | Nothing. After it stand the settings of a collection, and the next `collection` |
| `collection` | `inputs`, `outputs` | The numbers of the components that go in and that come out. Needed |
| | `array` | A type, and the weight of each input for each output, row by row. Without it the inputs stay as they are |
| | `offsets` | A type, and what is added to each output |

The types of an array and of its offsets are `signed-16`, `signed-32`, `float-32`
and `float-64`. A number of the first two is whole, and one of the others may be
written as `0.25` or `2.5e-1`. An error names the line of FILE. What an option
and FILE both ask for is refused, and so is what is asked for twice.

### Several pictures

A [JPX file](jpx.md) holds one or more pictures. Each INPUT becomes a codestream
and a layer that shows it, both numbered from 0 in the order given:

```sh
emuella-j2k encode first.png second.png third.png pages.jpx
```

A PGX file is thus a picture of one component here, not a component of a picture.
An INPUT can also be a raw J2K or HTJ2K codestream, with [extensions of Part
2](part2-encoding.md) or without them. It goes in byte for byte, and it needs
`--color`. A layer with more channels than that colour has, such as one of four
with `--color srgb`, also needs `--channels`, which says what they are:
`--channels 0=color:1,1=color:2,2=color:3,3=opacity`. A channel that the list
leaves out is in the file without a meaning, and `decode` does not show it.
Every colour needs a channel, or the layer is refused. The options of
[quality](#quality), [coding](#coding) and [packets](#image-tiles-and-packets)
hold for every input that is a picture.

Options of [files](#files) before the first `--layer` are of every layer, except
that metadata is then of the file as a whole. `--layer N` gives the options after
it to layer N alone, until the next `--layer`. These can follow it as well as come
before it, except where the table says otherwise:

| Option | Meaning |
|---|---|
| `--codestreams N,...` | After `--layer` alone: make the layer of these inputs, whose channels follow one another. The layer is as large as the smallest of them. Every layer from 0 on then has to say its own. An input can be in several layers, or in none, which leaves it in the file without being shown |
| `--label TEXT` | Name the layer, or before `--layer` the picture that they make together |
| `--baseline` | Of the file: list `jpxb`, which says that a baseline reader can show the first layer, and refuse what such a reader need not know |

These show the layers in turn, and `decode --frame` gives the pictures. Without
any of them the file has layers and no such pictures.

| Option | Without it |
|---|---|
| `--time MS`, the milliseconds until the next layer, or `--time wait` for as long as the user looks | 0, which shows the next one at once with this one |
| `--at X,Y`, where the layer goes in the picture | `0,0` |
| `--crop X,Y,WIDTH,HEIGHT`, the part of the layer to take | All of it |
| `--turn 90`, `180` or `270`, to turn that part clockwise; `90,flip`, to exchange left and right afterwards; `flip`, for that alone | As it is |
| `--scale WxH`, to which size to scale the result | Its own |
| `--keep on` or `off`, whether the layer stays when its time is over | `on` |
| `--canvas WxH`, the size of the picture | What holds every layer |
| `--repeat N`, how often to play it all again after the first time, up to 254, or `--repeat forever` | 0 |

`--canvas` and `--repeat` are of the file.

The library's [rules](jpx.md#writing-a-file) hold, and it adds what the file
needs, such as the list of the features that a reader must know. Each colour is
written with a precedence of 0 and as exact, which is an approximation of 1. The
lists of a file have at most 1,048,576 entries together, such as codestreams,
layers, those that a layer is of, and channels: what is said of every layer
counts for each. Other parts of a JPX file are for a
[program](adapters.md#writing-jpx-files) to write: layer extensions, codestreams
in pieces or in groups, opacity by a chroma key, samples that are fractions,
codestreams on a finer or coarser grid, a layer that comes again without a second
copy, and metadata of single codestreams.

### Movies

A [Motion JPEG 2000 file](motion-jpeg-2000.md#writing) gets one track of video.
Each INPUT is a frame of it, in the order given:

```sh
emuella-j2k encode --frame-rate 24000/1001 frame-*.png film.mj2
```

A shell puts the names of `frame-*.png` in the order of their characters, so
number such files with as many digits each. The Command Prompt and PowerShell of
Windows pass `frame-*.png` on as it stands, which names no file: give every name
there, or use the shell that comes with Git. A PGX file is a frame of one
component. An INPUT can also be a raw J2K or HTJ2K codestream, which goes in byte
for byte and, as the first, needs `--color`. As in a JPX file, more channels than
that colour has also need `--channels`; [several pictures](#several-pictures) has
an example. In a movie it has to say what every channel is.

- `--frame-rate N`, or `N/M`, is needed: N frames in M seconds, for all of them.
  With `--profile` it is the rate of the profile too.
- `--fields top-first`, `bottom-first` or `unknown` makes two fields of the lines
  of each picture, and says which is shown first. A codestream cannot be divided
  so, and is refused.

The options of [quality](#quality), [coding](#coding) and
[packets](#image-tiles-and-packets) hold for every frame, and so do
`--max-working-bytes` and `--max-output-bytes`. The first frame gives the size,
the components and, with the options of [files](#files), the colour, palette and
channels. The file has these once, so a frame that differs is refused. A movie
has no place for metadata, and is refused the options for it.

Each frame is written before the next is read, so a movie may be longer than
memory is large. No part of one can be read before its end is written.

Sound, edits, a second track and what else such a file can tell, such as its
date, its language or the size to show it at, are for a
[program](adapters.md#motion-jpeg-2000) to write.

`--coder high-throughput` and `mixed` go beyond ISO/IEC 15444-3:2007, which was
written before them, so [some readers may refuse such a
file](motion-jpeg-2000.md#writing).

### Limits

`--max-input-samples N` refuses a picture of more samples before their storage is
taken. The default is 268,435,456. When several PGX files supply one picture,
the limit applies to their combined sample count. The first file that takes
the total over the limit is named with the count so far and the original limit.

`--max-working-bytes N` limits the encoder's working storage.
`--max-output-bytes N` limits each codestream, including its comments.
A file may hold several codestreams and other data in addition.
`--max-threads N` bounds the threads of a program that was built with the
`parallel` feature, which otherwise uses as many as the machine runs at once. The
result does not depend on it.

### Examples

```sh
# Without loss, or with some, or at a quarter of a byte for each sample.
emuella-j2k encode photo.png photo.jp2
emuella-j2k encode --step 0.125 --psnr 42 photo.png photo.jp2
emuella-j2k encode --step 0.0625 --rate 2 photo.png photo.jp2

# High throughput.
emuella-j2k encode --step 1 photo.png photo.jph

# Layers for slow links, in tiles that a viewer can take one by one.
emuella-j2k encode --rate 0.25,0.5,1,2 --step 0.0625 --tile-size 1024x1024 \
    --progression rpcl --plt --tlm map.ppm map.jp2

# Slides of two seconds each, except the last, and again from the start.
emuella-j2k encode --time 2000 --repeat forever --layer 2 --time 5000 \
    one.png two.png three.png slides.jpx

# A small picture in the corner of a large one, as one picture.
emuella-j2k encode --layer 1 --at 1600,900 --scale 320x180 --label Speaker \
    talk.png camera.png lecture.jpx

# Colours and opacity that are in codestreams of their own.
emuella-j2k encode --color srgb --channels 0=color:1,1=color:2,2=color:3,3=opacity \
    --layer 0 --codestreams 0,1 photo.j2c mask.pgm photo.jpx

# A movie of 25 frames a second, at half a byte for each sample.
emuella-j2k encode --frame-rate 25 --step 0.0625 --rate 4 frame-*.png film.mj2

# Luminance and chrominance of 4:2:0, a file for each.
emuella-j2k encode --color sycc --separation 1x1,2x2,2x2 y.pgx cb.pgx cr.pgx frame.jp2
```

A frame of 12-bit X'Y'Z' samples for digital cinema at 2K, and at 4K, from PPM
files with a largest value of 4095:

```sh
emuella-j2k encode --profile cinema2k --frame-rate 24 --bytes all \
    --step 0.0625 --code-block 32x32 \
    --precincts 128x128,256x256,256x256,256x256,256x256,256x256 \
    --progression cprl --tile-parts component --tlm frame.ppm frame.j2c

emuella-j2k encode --profile cinema4k --frame-rate 24 --bytes all \
    --step 0.0625 --levels 6 --code-block 32x32 \
    --precincts 128x128,256x256,256x256,256x256,256x256,256x256,256x256 \
    --volume cprl,resolutions=0-5 --volume cprl,resolutions=6 \
    --progression cprl --tile-parts component --tlm frame.ppm frame.j2c
```

## `serve`

```text
emuella-j2k serve [options] PATH...
```

`serve` offers images to clients of [JPIP](jpip.md), which can view a part of a
large image after only the data for that part has come. It is the
[server](jpip.md#the-server) of `emuella-jpip-http`.

A PATH is a raw codestream, a JP2 or JPH file, or a directory of them. Of a
directory it takes the files whose names end in `.jp2`, `.jph`, `.jpx`, `.jpf`,
`.mj2`, `.mjp2`, `.j2k`, `.j2c`, `.jpc` or `.jhc`, in either case. It passes over
other files, hidden ones and directories in it. A link in it, or a file that
cannot be served, is named on standard error and left out. A PATH that is itself
a file must be one that can be served, and may be a link. A named pipe is not a
file that can be served. One that takes the place of a file while the program
starts does not hold it up on Linux, Android, Apple's systems and the BSDs, but
can on other Unix systems, until something writes to the pipe.

A JPX or Motion JPEG 2000 file can be served only when it is a JP2 file of one
codestream too. Clients then get that JP2 file, and not its layers, frames or
sound. A file that `encode` writes of either kind is not a JP2 file, and is
refused as what it is.

Clients know an image by the name of its file, without its directory, so two
files of one name are refused. No request can name anything else: what is served
is chosen when the program starts, and a file that comes later is not. When a
served file is written to, requests for it fail until the program is started
again. The program sees that by the length of the file and the time of its last
change. If both are put back as they were, it does not see it, and clients may get
parts of two images as one. To change an image, put a new file in the place of the
old one, and start the program again.

Standard error gives the URL of each image, and then the address where the
server listens:

```console
$ emuella-j2k serve harbour.jp2 --port 8080
emuella-j2k: http://127.0.0.1:8080/harbour.jp2 is "harbour.jp2"
emuella-j2k: listening on 127.0.0.1:8080 until a signal comes or standard input ends
```

- **Only programs on the same machine can reach it**, unless `--address IP`
  gives another address to listen on, which a warning then points out. There is
  no encryption, and it does not ask who a client is, so to serve others put a
  reverse proxy in front of it that does both. `--host NAME`, which may be
  repeated, is needed when clients know the machine by a name: a request for any
  other host is refused, except for `localhost` and addresses.
- `--port N` gives the port, which is otherwise a free one of the system's
  choice.
- `--max-connections N`, `--max-sessions N` and `--max-index-bytes N` change
  three of the [limits](jpip.md#limits-of-the-server) on what clients can use.
  The last must have room for the tile with the most packets. Each image and
  each connection takes an open file, and the program does not start when the
  system allows too few of them.

It stops in good order, with status 0, when an interrupt, quit, termination or
hang-up signal comes, or when standard input ends, so that a program that starts it
can stop it by closing a pipe. The same signal ends it at once when it comes again.
On Windows, Ctrl+C, Ctrl+Break and the closing of the console's window do what the
signals do.
`--ignore-input` leaves standard input alone. It is needed for a service whose
input is empty, and for a job in the background of a terminal, which the system
would suspend for reading.

## `fetch`

```text
emuella-j2k fetch [options] URL [PICTURE]
```

`fetch` gets an image from a JPIP server, or as much of it as a window needs,
with the [client](jpip.md#the-client) of `emuella-jpip-http`. URL is like
`http://host:port/image.jp2`. At least one of these must be asked for:

- PICTURE is the picture that `decode` writes from the file, in the same
  [formats](#formats) and with `--region`, `--reduce`, `--layers`,
  `--components`, `--format`, `--icc-intent`, `--black-point-compensation`,
  `--max-output-samples` and `--max-threads` as they are there.
- `--save FILE` is a codestream, or a JP2 or JPH file, with the data that came.
  When everything came it has the samples of the original, though it may
  [differ](jpip.md#what-the-codestream-has) in how they are divided and indexed.
  Otherwise the packets that did not come are empty in it, which every decoder
  reads as lower quality there. `--region`, `--reduce`, `--layers` and
  `--components` say what to get. A file that was a Motion JPEG 2000 file as well
  is no longer one, since its movie would tell of places in the original.

Both are of the one image that the server offers, so the options of `decode` for
[JPX](#jpx-files) and [Motion JPEG 2000 files](#motion-jpeg-2000-files) are
refused. Another server may offer a JPX file that is no JP2 file. Then no PICTURE
can be written, but `--save` alone writes the JPX file, which `decode --layer` can
read.

```sh
emuella-j2k fetch http://127.0.0.1:8080/harbour.jp2 mole.png \
    --region 7000,2000,900,600 --save mole.jp2
```

- `--max-bytes N` stops when about N bytes have come, headers included, and
  makes what it can of them. The server sends the whole window first at a low
  quality and then better, so that is a picture of lower quality and not a part
  of one. With `--stream jpt` it sends one tile after another, so the later
  tiles are missing instead. The headers of the image come in any case.
- `--step N` is the number of bytes that one request asks for, of 1,024 to
  134,217,728, and 1,048,576 without it. Standard error reports cumulative
  [response bytes and requests](jpip.md#sessions-and-lost-connections) after
  each step, including retries and a final reply too small for another message.
- `--stream jpt` asks for data by tiles instead of precincts. A server without
  such data refuses it. An image of very many precincts may come whole only in
  this way, since a server and a client keep account of only so many.
- `--max-cache-bytes N` is the most that is held at a time, 134,217,728 without
  it. An image or window that needs more is refused.
- `--max-time N` gives up when everything has not come after N seconds. Without it
  only [each request](jpip.md#safety) has a limit, so a slow server can take long.
  The time to find the address of the host may come on top of it, and so does the
  time to decode the picture and write the files.

The command first asks for the headers without a frame size. If the server
reports completion but the main header has supplied no readable image size,
the command stops without requesting image data or writing either output.
The [Rust client](jpip.md#windows-and-pictures) can also start with a known
frame size.

An option that the image cannot meet is refused before the rest is fetched,
such as a region outside it or a PNM file for a number of
components that it cannot hold. So is a file that exists already. For a few
images the headers alone do not tell enough, and such options are then refused
at the end.

Nothing is written before all that was asked for has come and the picture is
decoded. When the server or the connection fails for good, when the image on the
server changes, or when the command is
[interrupted](#commands-that-are-interrupted), no file is made or replaced.

[The client](jpip.md#safety) trusts no server, and has its limits. A server that
sends only a few bytes for each of a thousand requests is given up. The
connection is not encrypted.

`fetch` cannot put together an image of several tiles whose packet headers are
all in the main header, unless it has TLM marker segments, though `serve` offers
it.

## Files that are written

`decode`, `encode` and `fetch` never replace a file unless `--force` is given.
When any of their files exists, they write none. They refuse an OUTPUT that names
a file that they read, or that is a symbolic link to one.

The contents of every file that they make are in storage, and not only accepted
by the system, before they succeed or replace another file. That takes the
storage some time for each file, which a command that writes many of them feels,
such as `decode` with every frame of a movie. On the busy Linux machine where it
was measured, with an NVMe drive and Btrfs, it was between one and two
milliseconds for each small file, so a minute or two for 65,536 of them. A slower
drive takes longer.

`--force` writes to a new file beside OUTPUT, named `.emuella-j2k-*.tmp`, and
gives it the name of OUTPUT once everything is written. A file that replaces
another on Unix is created with mode `0600` subject to the process mask, then
takes the read, write and execute permissions of the other before anything is
written to it. It belongs to whoever runs the command. Other names of a
replaced file, or the file that a symbolic link led to, keep what they held.
An OUTPUT that is a device or a pipe is written to directly, and so is one
that leads to the file that standard output or standard error goes to, as
`/dev/stdout` does after `> image.png`.

When writing fails, the files that it made are removed and those that it was to
replace are as they were. One case is different: several files, such as a PGX set,
get their names one after another, so if that fails for one, those before it are
already replaced.

On Windows a new file has the permissions that its folder gives, also when it
replaces another. A file that is marked as read-only is not replaced, nor is one
that another program has opened without letting others delete it. The name of a
device, such as `NUL`, is a file that exists, and `--force` writes to it directly.
Names that differ only in case are the same file, and text ends its lines with a
line feed alone, as on other systems.

### Commands that are interrupted

An interrupt, quit, termination or hang-up signal ends `decode`, `encode` and
`fetch` at any moment, also while they wait for the reader of a pipe. That takes a
second or two, or as long as a slow drive needs for the file that it is storing.
They leave all of their files whole, or none of them and those that they were to
replace as they were. Then they end as the signal ends any program, so a shell ends
a loop of them too. One that comes when all is written can be too late for that, and
the command succeeds. More signals change nothing. A signal that the command was
started to ignore, as `nohup` does, stays ignored.

On Windows the same holds for Ctrl+C, Ctrl+Break and the closing of the console's
window, and the exit code is then 0xC000013A, which Windows gives to a program that
they end. But when the window is closed, Windows waits only a few seconds and then
ends the command, whether or not it has finished. On a slow drive that can leave a
file that is cut off.

Some things cannot be prevented:

- Any other end leaves what was written until then: `kill -9`, the Task Manager of
  Windows or `taskkill /F`, a closed window on a slow drive, a signal of another
  kind, such as that of a limit on the size of files, a crash, or a loss of power.
  Without `--force`, that can be an OUTPUT that is cut off, or some files of a set.
  With it, OUTPUT is either the old file or the whole new one, but
  `.emuella-j2k-*.tmp` files can stay beside it, and of a set only some may be
  replaced. What is left over may be deleted.
- A signal does the same when the system allows the command no thread to watch for
  it.
- What has gone to a device, a pipe or the file of standard output cannot be taken
  back.
