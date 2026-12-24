# Command line

`emuella-j2k` is the command-line program of the `emuella-j2k-cli` package. It
has five commands for a person or a script:

| Command | Does |
|---|---|
| [`info`](#info) | Tells what a JPEG 2000 or HTJ2K file holds, as text or JSON |
| [`decode`](#decode) | Writes a PNM, PGX or PNG picture from one |
| [`encode`](#encode) | Writes a codestream, or a JP2 or JPH file, from PNM, PGX or PNG pictures |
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

They also read [JPX files](#jpx-files), when an option asks for that.

`--help` lists the options of a command. An option takes its value as the next
argument or after `=`, and may come before or after the paths. It is given once,
unless its description says that it may be repeated. `--` ends the options, so
that a name may start with a hyphen.

`decode` and `encode` print nothing when they succeed, except the
[warnings](#broken-rules) of a JPX file that breaks rules. `serve` and `fetch`
tell how they go on standard error, for people: a script should not depend on
the words. A command that fails writes one message to standard error, after any
warnings or progress, writes nothing to standard output, and exits with status 2.

The other commands, `inspect`, `compare-pgx`, `measure-pgx`, `measure-jpx`,
`compare-rendered-tiff-rgb` and `compare-component-pgm`, serve the project's own
measurements and are described with [testing](testing.md). Their output may
change, so a script should not use them.

## `info`

```text
emuella-j2k info [--json] INPUT
emuella-j2k info --jpx [--json] [--max-boxes N] INPUT
```

`info` reads headers and boxes, and never decodes a sample. It tells the size,
the components and their coding, the tiles and layers, what a container adds, and
what `decode` gives of the whole image, as far as the headers tell: a rendered
picture, the components, both or neither. The coding is that of the main header,
which a tile may override for itself.

Control characters in text that comes from the file are escaped, so a file
cannot drive the terminal.

`--jpx` describes a [JPX file](#jpx-files) instead, with members of its own.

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
`--layer` or `--frame`.

### Rendering

Without `--components`, `decode` renders the colours that the file describes: it
applies its palette and channel definitions, and converts its colour space, to
greyscale or sRGB, with opacity where the file has any. This is the
[rendered decode](jp2-presentation.md) of the library, with its limits.

`--components` writes components as they are stored, before any palette or
colour conversion. `all` takes every component, and a list such as `0` or `2,1,0`
takes some, in that order. One component is then written as greyscale and three
as red, green and blue, whatever they are.

A file whose colour is given by an ICC profile of the restricted kind is rendered
through it. Any other profile needs `--icc-intent`, which chooses the rendering
intent: `perceptual`, `relative`, `saturation` or `absolute`.
`--black-point-compensation` may be added. Neither goes with `--components`. See
[any ICC profile](jp2-presentation.md#any-icc-profile).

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
nothing to do with the picture, or none, which is refused. A raw codestream that
needs Part 2 extensions gives a part of its picture only with `--components`. See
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
JPX it breaks. Ask for the JPX file to be told. A file that is a JPX file alone is
refused without them.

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

## `encode`

```text
emuella-j2k encode [options] INPUT... OUTPUT
```

`encode` writes one picture through the library's [general
encoder](general-encode.md). Without options it loses nothing: `decode` gives
back the samples of the picture. The options choose the same parameters as the
library, whose page tells which combinations it takes. The others are refused.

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

The name of OUTPUT chooses the format, unless `--format j2k`, `jhc`, `jp2` or
`jph` does.

| Format | Names | Holds |
|---|---|---|
| `j2k` | `.j2k`, `.j2c`, `.jpc` | A raw codestream |
| `jhc` | `.jhc` | A raw codestream, of high-throughput code-blocks unless `--coder` says otherwise |
| `jp2` | `.jp2` | A JP2 file, which only takes classic code-blocks |
| `jph` | `.jph` | A JPH file, which takes a codestream with high-throughput code-blocks, the default there |

A raw codestream has no place for a colour space, for opacity as such or for
metadata, so the options of [files](#files) are refused for one. The components
are written all the same.

### Quality

`--reversible`, the default, uses the 5-3 wavelet, which loses nothing when all
of it is kept. `--step SIZE` uses the 9-7 wavelet and quantises it. SIZE is the
step of the finest level in sample values: 1 is coarse for 8 bits, and 0.0625
fine. The steps of coarser levels follow from it. Two options give steps as the
codestream writes them, an exponent and a mantissa: `--derived-step E:M` for the
lowest sub-band, from which the others follow, and `--steps E:M,...` for every
sub-band, from the lowest resolution up and in the order HL, LH, HH.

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
| `--ht-passes cleanup` or `refinement`, for the high-throughput coder | `cleanup` |
| `--style LIST`, of `bypass`, `reset`, `terminate`, `causal`, `predictable` and `segmentation` | None |
| `--precincts WxH,...`, powers of two: one size, or one for each resolution from the lowest | The largest |
| `--guard-bits N`, 0 to 7 | What the samples need |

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

A JP2 or JPH file says what the components mean:

- `--color` is `grayscale`, `srgb`, `sycc`, `icc` for an ICC profile of the
  restricted kind, or in a JPH file only `any-icc` or `unspecified`. PNM and PNG
  files have a colour without it: their ICC profile, or else greyscale or sRGB.
  It is needed for PGX files, and for a PNG file that names a colour space other
  than sRGB without a profile. It names the colours and never converts them.
- `--icc-profile FILE` gives the profile of `icc`, which it chooses by itself,
  or of `any-icc`.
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
  where UUIDs are explained.

A codestream that exists already cannot be put into a file here, nor can a
palette of other colours or an animation be made. The [library](file-writing.md)
does more. No option chooses an [extension of Part 2](part2-encoding.md) either.

### Limits

`--max-input-samples N` refuses a picture of more samples before their storage is
taken; without it, the limit is 268,435,456. `--max-working-bytes N` and
`--max-output-bytes N` bound the storage and the codestream of the encoder, its
comments included.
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
`.j2k`, `.j2c`, `.jpc` or `.jhc`, in either case. It passes over other files,
hidden ones and directories in it. A link in it, or a file that cannot be
served, is named on standard error and left out. A PATH that is itself a file
must be one that can be served, and may be a link. A JPX file can be served only
when it is a JP2 file too.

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

It stops in good order, with status 0, when an interrupt, termination or hang-up
signal comes, or when standard input ends, so that a program that starts it can
stop it by closing a pipe. The same signal ends it at once when it comes again.
`--ignore-input` leaves standard input alone. It is needed for a service whose
input is empty, and for a job in the background of a terminal, which the system
would suspend for reading. On systems other than Unix, an interrupt ends the
program without good order.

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
  `--components` say what to get.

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
  134,217,728, and 1,048,576 without it. Standard error tells how much has come
  after each.
- `--stream jpt` asks for data by tiles instead of precincts. A server without
  such data refuses it. An image of very many precincts may come whole only in
  this way, since a server and a client keep account of only so many.
- `--max-cache-bytes N` is the most that is held at a time, 134,217,728 without
  it. An image or window that needs more is refused.
- `--max-time N` gives up when everything has not come after N seconds. Without it
  only [each request](jpip.md#safety) has a limit, so a slow server can take long.
  The time to find the address of the host may come on top of it, and so does the
  time to decode the picture and write the files.

The headers come first. An option that the image cannot meet is refused before
the rest is fetched, such as a region outside it or a PNM file for a number of
components that it cannot hold. So is a file that exists already. For a few
images the headers alone do not tell enough, and such options are then refused
at the end.

Nothing is written before all that was asked for has come and the picture is
decoded. When the server or the connection fails for good, when the image on the
server changes, or when an interrupt, termination or hang-up signal comes, no
file is made or replaced. While files are written, more signals do not end the
program sooner, but it ends within a few seconds of the first, even when a pipe
has no reader. On systems other than Unix, an interrupt then can leave files
that are not whole.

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

`--force` writes to a new file beside OUTPUT, named `.emuella-j2k-*.tmp`, and
gives it the name of OUTPUT once everything is written. A file that replaces
another is made for its owner's eyes alone, then takes the read, write and
execute permissions of the other before anything is written to it. It belongs to
whoever runs the command. Other names of a replaced file, or the file that a
symbolic link led to, keep what they held. An OUTPUT that is a device or a pipe is
written to directly, and so is one that leads to the file that standard output or
standard error goes to, as `/dev/stdout` does after `> image.png`.

When writing fails, the files that it made are removed and those that it was to
replace are as they were. Two cases are different. The files of a PGX set get
their names one after another, so if that fails for one, those before it are
already replaced. A command that is killed can leave `.emuella-j2k-*.tmp` files
behind, which may be deleted.
