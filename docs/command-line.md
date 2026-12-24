# Command line

`emuella-j2k` is the command-line program of the `emuella-j2k-cli` package. This
page describes the two commands that read a file for a person or a script. From
a source checkout, run them as

```sh
cargo run --release -p emuella-j2k-cli -- info image.jp2
cargo run --release -p emuella-j2k-cli -- decode image.jp2 image.png
```

Both take a raw J2K or HTJ2K codestream, or a JP2 or JPH file, of at most 4 GiB,
and need the [profiles](supported-profiles.md) that the library decodes.
`--help` lists the options of a command. An option takes its value as the next
argument or after `=`, an option may be given once, and `--` ends the options,
so that a name may start with a hyphen.

A command that fails writes one message to standard error, writes nothing to
standard output, and exits with status 2.

The other commands, `inspect`, `compare-pgx`, `measure-pgx`, `measure-jpx`,
`compare-rendered-tiff-rgb` and `compare-component-pgm`, serve the project's own
measurements and are described with [testing](testing.md).

## `info`

```text
emuella-j2k info [--json] INPUT
```

`info` reads headers and boxes, and never decodes a sample. It tells the size,
the components and their coding, the tiles and layers, what a container adds, and
what `decode` gives of the whole image, as far as the headers tell: a rendered
picture, the components, both or neither. The coding is that of the main header,
which a tile may override for itself.

Control characters in text that comes from the file are escaped, so a file
cannot drive the terminal.

`--json` writes one JSON object, with the same members for every input. A member
that does not apply is `null`, or an empty array. Members may be added in later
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

`decode` writes one picture, or for PGX one file for each component.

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

### Files

`decode` never replaces a file unless `--force` is given. When any of its files
exists, it writes none. It refuses an OUTPUT that names its own input, or that is
a symbolic link to it.

`--force` writes each picture to a new file beside OUTPUT, named
`.emuella-j2k-*.tmp`, and gives it the name of OUTPUT once every picture is
written. The new file has the read, write and execute permissions of the one that
it replaces, and belongs to whoever runs the command. Other names of a replaced
file, or the file that a symbolic link led to, keep what they held. An OUTPUT
that is a device or a pipe is written to directly, and so is one that leads to
the file that standard output or standard error goes to, as `/dev/stdout` does
after `> image.png`.

When writing fails, the files that it made are removed and those that it was to
replace are as they were. Two cases are different. The files of a PGX set get
their names one after another, so if that fails for one, those before it are
already replaced. A command that is killed can leave `.emuella-j2k-*.tmp` files
behind, which may be deleted.

### Limits

`--max-output-samples N` refuses an image of more samples before its storage is
taken, and is worth setting for files that others supply. `--max-threads N`
bounds the threads of a program that was built with the `parallel` feature.
