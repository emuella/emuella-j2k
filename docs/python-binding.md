# Python binding

Status: experimental and unpublished. The `emuella_j2k` extension module is
built from `crates/emuella-j2k-python`; no package or wheel is published, and
its Python surface carries no compatibility promise before the first release.

The binding is an adapter over the [Rust facade](rust-api.md). It calls the
facade and adds no codec behaviour: admission, sample values, descriptors,
encoded bytes and refusals are the facade's. Only two parts call other crates of
the project: the [conversion of colours](#colour-conversion) the one that the facade
renders ICC profiles with, and [JPIP](#jpip) the one that has its client and server.
The module also keeps the earlier
`Htj2kCodec` class and `version()` function unchanged. It supports
[Python 3.10 to 3.14](#versions-of-python).

## Decoding

`Decoder(data)` takes the whole input as `bytes`: a raw Part 1 or HTJ2K
codestream, which may use the
[Part 2 component transforms](part2-component-transforms.md),
[point transforms](part2-point-transforms.md),
[DC offsets, deadzone adjustments and precinct
lengths](part2-offsets-and-deadzones.md),
[trellis coded quantisation](part2-trellis-quantisation.md),
[arbitrary decomposition](part2-arbitrary-decomposition.md),
[symmetric kernels](part2-symmetric-kernels.md),
[precinct-dependent quantisation](part2-precinct-quantisation.md), the
[early bypass](part2-block-coder.md), and
[visual masking](part2-visual-masking.md), or a JP2 or JPH
file. It copies the data and inspects it once.
Damaged or truncated input fails closed with a typed exception, usually
`InvalidInputError`, there or at the first request that reaches the damage.
Each request then runs on that copy without
holding the global interpreter lock, so several threads may share one decoder.

```python
import emuella_j2k

decoder = emuella_j2k.Decoder(open("image.jp2", "rb").read())
print(decoder.info["format"], decoder.info["support"])

components = decoder.decode(region=(16, 8, 64, 32), reduce=1)
rendered = decoder.decode(mode="rendered")
red = rendered.planes[0]  # a numpy array of shape (height, width)
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `info` | `inspect` | dictionary of format, support status, image, codestream kind and container boxes |
| `rendered_shape(**icc)` | `decode_shape` | dictionary describing the whole-image rendered output, with the two ICC arguments below |
| `describe(**request)` | `decode_partial_info` and `decode_partial_component_info` | dictionary of the window, colour model and component descriptors |
| `describe_rendered(**request)` | `decode_rendered_description` or `decode_rendered_partial_description` | dictionary of the window, colour model and rendered channels in output order |
| `decode(**request)` | `decode_partial`, `decode` or `decode_rendered_partial` | `DecodedImage` |

`describe` answers component-mode requests only. For a rendered request it
first raises the facade's own refusal, if any, and otherwise raises
`UnsupportedError` with feature `"component_layout"`. For the channels of
`decode(mode="rendered", ...)`, use `describe_rendered` with the same
arguments except `mode`. It checks limits and plans the output without
reconstructing pixels. Damaged packets and invalid palette indices can
still prevent decoding.

This example uses a 4:2:0 sYCC file that admits the crop and reduction.

```python
request = dict(region=(1, 2, 9, 4), reduce=1)
plan = decoder.describe_rendered(**request)
for channel in plan["components"]:
    print(channel["width"], channel["height"], channel["dtype"])
image = decoder.decode(mode="rendered", **request)
assert image.components == plan["components"]
```

Each rendered channel has `source_component=None`. Use its own geometry,
`precision`, `signed` and native NumPy `dtype`, since opacity can have a
different precision from colour. The `color_model` specifies the order.
Greyscale has one channel. RGB is red, green, blue. Both `"rgba"` and
`"rgba_premultiplied"` add opacity last. In the latter the colours already
include the opacity factor.

### Requests

Requests take keyword arguments only:

| Argument | Default | Meaning |
| --- | --- | --- |
| `mode` | `"components"` | `"components"` for native codestream components, or `"rendered"` for the presentation the facade admits |
| `region` | `None` | `(x, y, width, height)` on the full-resolution reference grid, relative to the image origin |
| `tile` | `None` | `(tile_x, tile_y)` of one tile |
| `reduce` | `0` | resolution levels to discard |
| `components` | `None` (all) | source component indices, in output order |
| `max_quality_layers` | `None` (all) | a positive leading-layer limit |
| `component_domain` | `"image"` | `"image"` or `"codestream"` component indices |
| `max_threads` | `None` (the facade's default budget) | the facade's thread limit, honoured exactly |
| `max_output_samples` | `None` | the facade's output-sample limit |
| `any_icc_profile` | `None` | an intent with which to render any ICC profile: `"perceptual"`, `"media_relative_colorimetric"`, `"saturation"` or `"icc_absolute_colorimetric"` |
| `icc_black_point_compensation` | `False` | whether that rendering compensates for the profile's black point |

Component mode calls `decode_partial`. Rendered mode calls `decode` for the
whole image and `decode_rendered_partial` for a region, tile or reduction; a
whole-image rendered request must use the image component domain. The facade
validates every other combination and refuses it with a typed exception.

The ICC arguments are the facade's
[`any_icc_profile` and `icc_black_point_compensation`](rust-api.md) options.
They apply to every rendered request, for the whole image or for a region, tile
or reduction. As in the facade, a component-mode request does not use them.

### Results

`DecodedImage` has `width`, `height` and `color_model` for the decoded window,
`components`, a list of component descriptor dictionaries in output order, and
`planes`, a tuple holding one C-contiguous two-dimensional numpy array per
output component. Each array has shape `(height, width)` from its descriptor
and keeps its samples alive after the image and decoder are gone. Mutating
a plane does not change other planes or subsequent decodes. NumPy can
expose the storage as a view with its own base object, so `OWNDATA` need
not be set.

The array type holds the stored precision rounded up to 8, 16 or 32 bits with
the component's signedness: `uint8`, `int8`, `uint16`, `int16`, `uint32` or
`int32`. A 20-bit signed component, for example, decodes to `int32` with its
values sign-extended. Each descriptor's `dtype` key names that type.

Colour models are `"grayscale"`, `"rgb"`, `"rgba"`, `"rgba_premultiplied"`,
`"ycbcr"`, `"cmyk"` and `"unknown"`. Only the arrays of `decode` use
[numpy](#numpy); inspection, descriptions and refusals do not import it.

### Sources read as needed

`SourceDecoder(source)` decodes a raw codestream that it does not hold in
memory. `source` is a path, as `str` or `os.PathLike`, or a binary file object
with `seek`, `tell` and `read`. Opening reads the headers once, and each request
then reads the packets of the tiles that it needs.

```python
decoder = emuella_j2k.SourceDecoder("large.j2k")
window = decoder.decode(region=(40_000, 25_000, 1024, 1024), max_threads=4)
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `SourceDecoder(source, max_header_bytes=None, max_markers=None, max_tile_parts=None)` | `SourceDecoder::open_with_limits` | a decoder |
| `describe(**request)` | `SourceDecoder::info` and `component_info` | the dictionary that `Decoder.describe` returns, without a read |
| `decode(cancel=None, **request)` | `SourceDecoder::decode_with_stop` | `DecodedImage` |
| `retained_bytes`, `release_retained()` | the same names | the bytes of plans and storage kept for later requests, and their release |

Requests take the arguments of `Decoder` but `mode` and the ICC arguments,
because the facade's `SourceDecoder` gives native components alone. `cancel`
takes a `CancelFlag`, whose `cancel()` from another thread stops the decode with
`CancelledError`. An opening limit that the codestream exceeds raises
`UnsupportedError`, as the facade refuses it.

A JP2 or JPH file raises `UnsupportedError` with feature `"input_format"`:
`SourceFileDecoder(source)` reads those. It takes the same sources and gives
rendered images and native components.

```python
decoder = emuella_j2k.SourceFileDecoder("large.jp2")
window = decoder.decode(mode="rendered", region=(40_000, 25_000, 1024, 1024))
```

| Member | Facade operation | Result |
| --- | --- | --- |
| `SourceFileDecoder(source, max_boxes=None, max_bytes=None, max_header_bytes=None, max_markers=None, max_tile_parts=None)` | `SourceFileDecoder::open_with_limits` | a decoder |
| `info` | `metadata` | the dictionary that `Decoder.info` is, though `support_detail` can give a more exact reason |
| `rendered_shape(**icc)` | `rendered_shape` | what `Decoder.rendered_shape` returns, without a read |
| `describe(**request)` | `partial_info` and `partial_component_info` | what `Decoder.describe` returns or raises, without a read |
| `describe_rendered(**request)` | `rendered_description` or `rendered_partial_description` | the rendered channel description, without another source read |
| `decode(cancel=None, **request)` | `decode_partial_with_stop`, `decode_rendered_with_stop` or `decode_rendered_partial_with_stop` | `DecodedImage` |
| `retained_bytes`, `release_retained()` | the same names | as for `SourceDecoder` |

Requests take all the arguments of `Decoder`, with one difference: component
requests are served as `SourceDecoder` serves them. Opening reads the headers of
the file's boxes, the contents of those that describe the image and the headers
of the codestream, and passes over the rest. `max_boxes`, which is 65,536, counts
the boxes at the top level of the file and directly in its JP2 Header box, and the
compatible brands in its File Type box. `max_bytes`, which is 256 MiB, counts the
contents that are read. More than either raises `ResourceLimitError`. The facade's
[files read on demand](jp2-presentation.md#files-read-on-demand) says what is
refused at another time than in memory.

With either class, the source must not change while the decoder is in use.
Nothing else may move a file object's position, which the decoder leaves
anywhere, or close it. Several threads may share a decoder. They read a file
object in turn, holding the global interpreter lock only within its methods.
Those methods cannot use the decoder, nor wait for a thread that does.

A source that cannot be opened, ends early or fails raises `SourceError`. What
a file object raised, or the `OSError` of a path that does not open, is its
`__cause__`. An exception that is not an `Exception`, such as
`KeyboardInterrupt`, passes through unchanged.

### Metadata of files

`read_file_metadata(data, max_boxes=None, max_bytes=None)` calls the facade's
function of that name. It returns the XML, UUID, UUID Info and Intellectual
Property boxes of a JP2 or JPH file, given as `bytes`, in the file's order. It
does not read the codestream.

`read_source_file_metadata(source, max_boxes=None, max_bytes=None)` returns the
same from a path or a file object, as `SourceFileDecoder` takes them, and passes
over the contents of every other box but those that describe the image. Its
limits count what those of `SourceFileDecoder` count, whether or not a box is
returned, and `max_bytes` also counts the contents of the metadata boxes. Those of
`read_file_metadata` count the boxes that it returns alone.

```python
for found in emuella_j2k.read_file_metadata(data):
    if found["box"][0] == "xml":
        print(found["place"], found["box"][1].decode())
```

Each box is a dictionary. `place` is `"file"`, or `"jp2_header"` for a box
within the JP2 Header box. `box` is a tuple as the `metadata` of
[`FileOptions`](#files) takes it, with UUIDs as 16 `bytes`.

`read_file_icc_profiles(data, *, max_boxes=None, max_bytes=None)` returns the ICC
profiles in the file's Colour Specification boxes, and
`read_source_file_icc_profiles(source, *, max_boxes=None, max_bytes=None)` those of
a path or a file object. A file without a profile gives an empty list.

```python
for found in emuella_j2k.read_file_icc_profiles(data):
    print(found["specification"], found["method"], len(found["profile"]))
```

Each profile is a dictionary. `profile` is its `bytes` as the file has them, which
nothing parses, so one that is damaged is given too. `method` is
`"restricted_icc"` or `"any_icc"`, as a `color` of [`FileOptions`](#files) has it.
`specification` is the number of the box among the Colour Specification boxes, from
0, counting those without a profile. The colour of the file is that of box 0.

The limits of `read_file_icc_profiles` count the boxes with a profile and their
contents. Those of `read_source_file_icc_profiles` count every box that is passed
over, as for the metadata, and the bytes of the signature, File Type and JP2 Header
boxes. Past either, `ResourceLimitError` is raised.

## Colour conversion

`IccProfile(data)` takes an ICC profile of version 2 or 4 as `bytes`, copies it,
and checks its header and table of tags. `info` is what the header says, and
`convert` turns colours of the profile's device into sRGB, linear sRGB or XYZ. The
numbers are those of
[`emuella-j2k-icc`](../crates/emuella-j2k-icc/README.md), whose guide gives the
equations and the order in which a profile's tags are used.

```python
data = open("inks.jph", "rb").read()
(found,) = emuella_j2k.read_file_icc_profiles(data)
profile = emuella_j2k.IccProfile(found["profile"])
print(profile.info["color_space"], profile.info["channels"])  # cmyk 4

print(profile.convert([0.1, 0.9, 0.8, 0.0]))  # one colour: a tuple of three

inks = numpy.stack(emuella_j2k.Decoder(data).decode().planes, axis=-1)
xyz = profile.convert(inks / 255, "xyz", intent="media_relative_colorimetric")
```

| `info` | Values |
| --- | --- |
| `version` | the major version, the minor version and the bug fix, as `(4, 3, 0)` |
| `device_class` | `"input"`, `"display"`, `"output"` or `"color_space"` |
| `color_space` | `"xyz"`, `"lab"`, `"luv"`, `"ycbcr"`, `"yxy"`, `"rgb"`, `"grayscale"`, `"hsv"`, `"hls"`, `"cmyk"`, `"cmy"`, or `"n_color"` for one named by its number of channels alone |
| `channels` | the numbers in each colour, 1 to 15 |
| `pcs` | the space in which the profile gives colours before they are converted, `"xyz"` or `"lab"` |
| `rendering_intent` | the intent that the profile names. `convert` does not use it |

`convert(colors, output="srgb", *, intent="perceptual",
black_point_compensation=False)` takes the four intents by the names that
`any_icc_profile` has. Black-point compensation maps the profile's black to that of
the output, as [rendering does](jp2-presentation.md#black-point-compensation).

`colors` is one of:

- a list or tuple of numbers, which is one colour and gives a tuple of three
  floats. It needs no numpy.
- a numpy array of `float16`, `float32` or `float64`, whose last dimension is the
  channels, whatever others come before it. It gives a new `float64` array with the
  same dimensions but 3 for the last. The mask of a masked array is left out, and
  the numbers under it are converted like the others.

**What goes in** is 0 to 1 for every channel, so a sample of `B` bits without a sign
is divided by `2**B - 1` first. The channels are in the order of the space's name,
such as red, green, blue, or cyan, magenta, yellow, black; those of `"n_color"` are
in the profile's own order. A channel of L\*a\*b\* data is a place between the
least and the greatest that its encoding holds: `L / 100`, `(a + 128) / 255` and
`(b + 128) / 255`. A number below 0 or above 1, or that is not a number, is refused
with its place in the array. Nothing is clipped on the way in, unlike in the Rust
crate, so use `numpy.clip` where resampling went past an end.

**What comes out** depends on `output`:

| `output` | Three numbers | Clipped |
| --- | --- | --- |
| `"srgb"` | red, green and blue with the sRGB encoding | to 0 to 1, the only one that is |
| `"linear_srgb"` | red, green and blue in proportion to light | no: below 0 or above 1 for a colour outside the gamut |
| `"xyz"` | X, Y and Z relative to D50, whose white is 0.9642, 1 and 0.8249 | no: a profile and black-point compensation can both give less than 0 |

The numbers of an `"icc_absolute_colorimetric"` conversion are relative to a perfect
diffuser, so white paper is darker than 1. The others are relative to the medium.
Nothing is rounded: multiply sRGB by 255 and round it for `uint8`.

`InvalidInputError` is for a profile that is damaged, cut off or contrary to its
version, and for one without a tag that it must have. That includes a profile with
colorants and curves alone, or a grey curve alone, that the crate does not evaluate
for its class, colour space or connection space: the message names a tag that it
would need, such as the table `A2B0`. `UnsupportedError`, with the feature
`"color_model"`, is for one that is not converted:

- of a major version other than 2 and 4;
- a DeviceLink, Abstract or NamedColor profile;
- with only floating-point tags (`D2B0` to `D2B3`) for the intent;
- with a table that is a `lut8Type` to XYZ, which has no encoding for it, or that
  does not give three numbers;
- with a parametric curve of a function type other than 0 to 4; and
- for black-point compensation, one whose colours are not grey, RGB, CMYK or
  L\*a\*b\*, a CMYK profile whose only tags from the profile connection space are
  floating-point (`B2D0` to `B2D3`), or an `"icc_absolute_colorimetric"` conversion.

[What is refused](../crates/emuella-j2k-icc/README.md#what-is-refused) in the guide
of the crate has the details.

`IccProfile` refuses what the header and the table of tags show, and `convert` the
rest: it reads only the tags that its intent needs, so it can refuse one intent and
serve another. A shape, type, number or name that does not fit is an
`InvalidArgumentError`.

An array is copied first, so another thread can write to it or change its shape
meanwhile. It is then converted without the global interpreter lock, on one thread,
and threads can share a profile. Between parts of the array Python handles its
signals, so an interrupt from the keyboard ends a long one. There is no limit on
the work: each colour reads up to two to the power of its channels points of a
table, 16 for four inks and 32,768 for fifteen channels. Each call reads the
profile's tags again, so convert many colours in one array rather than one at a
time.

There is no function for sYCC, since the facade has none that is public. A file with
sYCC colour decodes to sRGB with `mode="rendered"`.

## JPX files

`JpxFile(data, *, max_boxes=None, max_bytes=None)` takes a
[JPX file](jpx.md) as `bytes`, copies it and reads its boxes. The limits are those
of the facade's `JpxLimits`. A raw codestream, and a file without `jpx ` in its
File Type box, raise `UnsupportedError`.

```python
file = emuella_j2k.JpxFile(data)
print(file.info["layer_count"], file.departures)

picture = file.decode_layer(0)          # a DecodedImage
for frame in file.compose():            # one picture at a time
    show(frame.image.planes, frame.duration)
```

A file can [break some rules](jpx.md#departures) and still be read. `departures`
lists them, each a dictionary of `rule`, its `clause`, a `message`, the `offset` of
the first box that breaks it, and `doubt`. When `doubt` is an offset, the break
leaves a picture in doubt, and the file gives descriptions but no codestream,
layer or picture. Opening such a file issues one `JpxDepartureWarning`, a
`UserWarning` that names the rules. The `warnings` module turns it into an error
or silences it, and by default shows a warning of the same text only once for a
line of the program. `departures` always has the list.

`Decoder` and `SourceFileDecoder` also take a JPX file that lists `jp2 `, as the
JP2 file that it is. They give its first image, and only with `mode="components"`
where the file has several codestreams, and do not say which rules it breaks.
Choose `JpxFile` to have the list and everything else in the file.

These describe the file, with the names of the facade as keys. A key whose box is
absent is `None`. Bytes are `bytes`, and sizes and places are tuples.

| | Gives |
|---|---|
| `info` | `brand`, `minor_version`, `compatible_brands`, `requirements`, the numbers of `codestreams`, `top_level_codestreams`, `layers` and, with those of extensions, `layer_count`, the `composition`, `extensions`, `presentation_threads`, `data_references` and `departures` |
| `codestream(index)` | Its `offset` and `length`, or `fragments`, and the `image_header`, `component_formats`, `palette` and `component_mapping` that apply to it |
| `layer(index)` | Its `codestreams`, and the `color_specifications`, `channel_definitions`, `opacity`, `registration`, `resolution` and `pixel_formats` that apply to it |
| `instructions(set, *, extension=None, group=None, start=0, count=None)` | Instructions of a set of the composition, or of a group of an extension, from `start` |
| `metadata()` | For each metadata box: its `place`, the index of its `parent`, its `type`, and a `box` such as `("label", text)`, `("number_list", entities)`, `("identified", id, data)` or `("contents", data)` |
| `entities(index, repetition=0)` | What a number list stands for in a repetition of the extension that it is in |

A file of a few bytes can say that it has millions of layers, so `info` counts
them, and `layer` describes one.

- `read_codestream(index)` returns the bytes of a codestream, joined when it is in
  fragments. `Decoder` decodes them, whole or in part.
- `decode_layer(index)` renders a layer. It takes `max_threads`,
  `max_output_samples`, `any_icc_profile` and `icc_black_point_compensation`, as
  `Decoder.decode` does. A layer is always rendered whole.
- `compose(thread=0)` returns an iterator, `JpxFrames`, that renders each picture
  when it is asked for it. It takes the same options, and
  `max_frame_instructions`, `max_frame_samples` and `max_held_samples`. A
  `JpxFrame` has the `image`, always of red, green, blue and opacity, the
  `duration` and the `start` in milliseconds. A `duration` of `None` waits for the
  user, and a `start` of `None` follows such a picture. Threads from 1 to
  `info["presentation_threads"]` add the pictures of extensions.

An iterator holds one picture and the layers that a later one uses again. A
refusal ends it. Each request runs without the global interpreter lock, so
threads may share a file, and also an iterator: each picture then goes to one of
them. Every request reads the boxes again within the same limits, which takes
time in proportion to their number.

### Writing a JPX file

`write_jpx(contents)` returns the file that a `JpxContents` describes, as `bytes`.
The codestreams come from `Encoder.encode` or from anywhere else, Part 2
included, and are kept as they are. A list of them and a colour are enough:

```python
srgb = {"method": "enumerated", "space": 16}
file = emuella_j2k.write_jpx(
    emuella_j2k.JpxContents(
        [first, second],
        srgb,
        composition={
            "width": 640,
            "height": 480,
            "repeats": None,                    # for ever; 0, and no key, are once
            "instruction_sets": [
                {
                    "tick": 1,                  # milliseconds
                    "instructions": [{"life": 40}, {"life": 60}],
                }
            ],
        },
        metadata=[{"place": ("file",), "type": b"xml ", "box": ("contents", xml)}],
    )
)
```

| Parameter | What it takes |
|---|---|
| `codestreams` | `bytes` for each codestream, or `(bytes, lengths)` to write it in pieces |
| `color` | The colour of every layer without another, as a dictionary of `color_specifications` |
| `codestream_groups` | Lists of codestreams, and of such lists, at most 32 in one another |
| `piece_order` | `(codestream, piece)` for each piece, in the order to write them |
| `default_codestream_header`, `codestream_headers` | What `codestream(index)` gives, for all and for each |
| `default_layer_header`, `layer_headers` | What `layer(index)` gives, for all and for each |
| `composition` | `width`, `height`, `repeats`, and `instruction_sets` of `repeats`, `tick` and the `instructions` that `instructions(set)` gives |
| `extensions` | `repetitions`, `frames`, `start`, `codestream_headers`, and `groups` of `layer_headers` and `instruction_sets` |
| `metadata` | What `metadata()` gives |
| `stated_features`, `vendor_features` | Numbers of features, and `(id, display)` for each of a vendor |
| `baseline` | Whether to state that the file is of the JPX baseline |

[Writing a file](jpx.md#writing-a-file) says what the library fills in and what it
refuses. The dictionaries have the keys that reading gives, so those of one file
can go into another. A key that is absent or `None` leaves the box out, or takes
the default of the facade. The keys `offset`, `length` and `fragments` of a
codestream and `codestreams` of a layer say where a file has them, and are not
used. For sets, `instructions` is the list and not the number that `info` gives,
and an instruction whose `life` is `None` waits for the user.

A key that the library does not know, a name that is not one of its names and a
value beside a choice that leaves it unused raise `InvalidArgumentError`, and a
value of another type raises `TypeError`. A description that breaks a rule of the
file raises one of the library's errors, and there is no file then. All lists
together have at most 1,048,576 entries, each counted as often as it is named.

A `JpxContents` copies the dictionaries and lists, and holds the `bytes` of the
codestreams. It cannot be changed, and threads may write the same one at once.
Writing runs without the global interpreter lock.

## Motion JPEG 2000 files

`Mj2Movie(source, *, max_file_bytes=None)` reads a
[Motion JPEG 2000 file](motion-jpeg-2000.md), which is any whose File Type box
lists `mjp2`. `source` is the `bytes` of a file, a path, or a binary file object
with `seek`, `tell` and `read`. A path or file object is read whole, once, and
`max_file_bytes` limits its length, by default to 256 MiB. Opening decodes no
frame.

```python
movie = emuella_j2k.Mj2Movie("film.mj2")
for number in movie.info["tracks"]:
    track = movie.track(number)
    print(track["media"], track["language"], track["sample_count"])

frame = movie.decode(1, 0)                      # the first frame, a DecodedImage
shown = movie.sample_at(1, 90, 30)              # what is shown after three seconds
if shown:
    frame = movie.decode(1, shown["sample"]["index"], mode="rendered")
```

| | Gives |
|---|---|
| `info` | `compatible_brands`, `timescale`, `duration`, `creation_time`, `modification_time`, `rate`, `volume`, `matrix`, and the numbers of the `tracks` |
| `track(id)` | Its `media`, `"video"`, `"audio"` or `"other"`, its times, language, layer, size and place in the movie, its `edits`, the `descriptions` of its samples, and `sample_count` |
| `sample(track, index)` | The `offset` and `length` of a sample, its `description`, `decode_time`, `composition_time` and `duration` |
| `sample_data(track, first, count=1)` | The bytes of samples, one after another: values of audio as they are in the file, or the boxes of a frame |
| `sample_at(track, time, timescale)` | What the track shows `time / timescale` seconds after the movie starts, [through its edits](motion-jpeg-2000.md#time): the `sample`, the `media_time` within the track and the number of the `edit`. `None` where it shows nothing |
| `decode(track, index)` | A frame, as `Decoder.decode` gives an image and with the same arguments |

Keys and values have the form that [those of JPX files](#jpx-files) have. A
`matrix` is `(a, b, c, d, tx, ty)`, a language is a `str`, and an edit is a
`duration` with a `content` of `("empty",)`, `("media", time)` or
`("dwell", time)`. Numbers that the file has in fixed point stay as they are.

A frame can have two fields. `decode` takes `picture`: `"frame"`, the default,
puts them together, `"first_field"` and `"second_field"` are in the order of the
file, and `"top_field"` and `"bottom_field"` are by their lines.

Samples of a file may share their bytes, so `sample_data` refuses to return more
bytes than the whole file has. Each request reads the boxes again, and holds the
global interpreter lock only to make what it returns, so threads may share a
movie.

### Writing a Motion JPEG 2000 file

`Mj2Writer(file, timescale)` writes a file one frame at a time and holds none of
them. `file` is a path, or a binary file object with `write`, which is never
sought. `timescale` is the units per second of the movie's durations, and each
track has its own.

```python
encoder = emuella_j2k.Encoder()
with emuella_j2k.Mj2Writer("film.mj2", 600) as film:
    video = film.add_video_track(24, emuella_j2k.FileOptions("srgb"))
    audio = film.add_audio_track("twos_complement", 2, 16, 48000)
    for picture, sound in source:
        film.encode_frame(video, picture, encoder, 1)    # one 24th of a second
        film.write_audio(audio, sound)
```

| Method | What it does |
|---|---|
| `add_video_track(timescale, file, ...)` | Adds a track of frames and returns its number. `file` is the `FileOptions` of a JP2 file without a header or metadata. The keyword arguments have the names and values that `track` and its `descriptions` give, and `display_size` is their `(width, height)` |
| `add_audio_track(encoding, channels, bits_per_sample, sample_rate, ...)` | Adds a track of audio, `"offset_binary"` or `"twos_complement"` |
| `encode_frame(track, image, encoder, duration, ...)` | Encodes an image, with the arguments of `Encoder.encode`, and adds it. An image for a track of two fields is the whole frame |
| `write_frame(track, codestreams, duration)` | Adds a frame that is encoded: the `bytes` of a codestream, or a list of those of its two fields |
| `write_audio(track, samples)` | Adds audio as it is. The file has a table entry for each call, so give many samples at once |
| `set_edits(track, edits)` | Sets the edits, in the form that `track` gives them |
| `finish()` | Writes the description of the movie, without which there is none |
| `discard()` | Gives up a file that is not finished |

A `with` block finishes the file, or discards it after an exception.

- **A path** has its file when `finish` returns, and until then keeps any that it
  had. The frames go to a temporary file in the same folder, whose name starts
  with `.emuella-j2k-`. It is removed when the file is discarded, when a write
  fails and when an unfinished writer is deleted; a process that is killed leaves
  it. `finish` has the system store the file before it gets its name, and raises
  the `OSError` where that fails. A link stays, and the file that it leads to is
  replaced, or made where there is none. A device or a pipe is written directly.
- **A file object** gets at most 1 MiB in each call of `write`, which returns how
  many bytes it took. The writer does not flush or close it, and cannot take back
  what it has written when the file is discarded.

A refused call and a cancelled `encode_frame` write nothing and change nothing, so
the file can go on. A write that fails raises its own exception: an `OSError` of a
path, or whatever the file object raised. The file is then incomplete, and every
later call but `discard` raises `InvalidArgumentError`. A second thread that calls
a writer at the same time, or a `write` that calls the writer it is writing for,
gets that error too and does not wait. Encoding and writing to a path run without
the global interpreter lock.

## Encoding

`Encoder` holds how to encode images, `encode` returns a raw codestream and
`encode_file` a JP2 or JPH file, both as `bytes`. They call the facade's
`encode_general_with` and `encode_general_file`, so the
[general encoding guide](general-encode.md) says what each parameter means,
which combinations are refused, how layers meet their targets and how much
storage an encode needs. A raw codestream can also use
[extensions of Part 2](#extensions-of-part-2). Encoding reads the buffer protocol
and does not import numpy.

```python
import emuella_j2k

encoder = emuella_j2k.Encoder(
    coding=emuella_j2k.Coding(
        decomposition_levels=4, block_coder="high_throughput"
    ),
    component_transform=True,
    tile_size=(1024, 1024),
    max_threads=4,
)
image = ...  # a numpy array of shape (height, width, 3)
codestream = encoder.encode(image)
file = encoder.encode_file(image, emuella_j2k.FileOptions("srgb", format="jph"))
```

The defaults are reversible: `Encoder().encode(image)` gives a codestream that
decodes to the samples of `image`.

| Member | Facade operation | Result |
| --- | --- | --- |
| `Encoder(...).encode(image, ...)` | `encode_general_with` | a raw codestream |
| `Encoder(...).encode_file(image, file, ...)` | `encode_general_file` | a JP2 or JPH file |
| `Encoder(...).requirements(image, ...)` | `general_encode_requirements` | dictionary of `component_samples`, `code_blocks` and `working_bytes`, with every check that comes before the samples |
| `Encoder(...).component_depths(image, ...)` | `general_encode_component_depths` | a list of the depths of the [codestream's components](#component-stages) |
| `Encoder(...).decorrelation(image, components, kept, ...)` | `general_encode_decorrelation` | dictionary of the `array` and `offsets` of a [component collection](#component-stages), and `variances` |
| `wrap_codestream(codestream, file)` | `wrap_codestream` | a file that holds the codestream's bytes unchanged |

### Images

`image` is one of:

- an array of shape `(height, width)`;
- an array of shape `(height, width, components)` or, with `layout="CHW"`,
  `(components, height, width)`; or
- a list or tuple with an array of shape `(height, width)` or a `Component`
  for each component, whose types, precisions and sizes may differ.

An array is any object with Python's buffer protocol, such as a numpy array or
a `memoryview`, of integers of 8, 16, 32 or 64 bits, signed or unsigned, or
booleans, in either byte order and with any strides. Its type tells whether the
samples are signed. A Boolean buffer (format `?`) gives unsigned samples of
0 for false and 1 for true. Any non-zero byte means true, even with an explicit
precision such as `precision=8`.

| Argument of each member with an `image` | Default | Meaning |
| --- | --- | --- |
| `layout` | `"HWC"` | where the components of a three-dimensional array are |
| `precision` | `None` | the precision of the samples, 1 to 27 bits; without it, 1 for booleans and the whole of an 8-bit or 16-bit type. Wider types need it |
| `size` | `None` | `(width, height)` of the image area on the reference grid; without it, the size of the first component that has no subsampling |
| `origin` | `(0, 0)` | the image area's first column and row on the reference grid |
| `cancel` (not `requirements` or `component_depths`) | `None` | a `CancelFlag` |

`Component(samples, precision=None, separation=(1, 1), quantization=None,
guard_bits=None, coding=None, region=None)` gives a component a precision, a
horizontal and vertical distance between samples, a coding and a region of
interest of its own. What it leaves out is the call's precision and the
encoder's coding. Its array must have exactly the rows and columns that a
component of that separation has in the image area.

`region` marks the samples that are coded before all others, by the facade's
[region of interest](general-encode.md#region-of-interest). It is a tuple
`(x, y, width, height)` in the columns and rows of the component's array, or a
mask: an array of that shape, of booleans or 8-bit integers, whose samples that
are not zero make the region. A mask is copied with the samples. Under
`component_transform`, give components 0, 1 and 2 the same region, because a
sample of the image is made of all three.

```python
layers = ("bytes", [20_000, None])  # the face is whole before the rest
encoder = emuella_j2k.Encoder(layers=layers, component_transform=True)
planes = [emuella_j2k.Component(image[..., i], region=face) for i in range(3)]
codestream = encoder.encode(planes)
```

A sample outside its precision is refused, never clipped or masked, whatever
the width of the array's type.

### Parameters

Every parameter of `Encoder` is a keyword argument:

| Argument | Default | Meaning |
| --- | --- | --- |
| `coding` | `Coding()` | levels and code-blocks, of every component without its own |
| `quantization` | `"reversible"` | `"reversible"`; one `(exponent, mantissa)` step from which the others derive, as [`derived_step_for_size`](#a-step-by-its-size) gives it; or a list of steps for LL, then HL, LH and HH of each level from the coarsest |
| `guard_bits` | `None` | 0 to 7, or the encoder's choice |
| `progression` | `"LRCP"` | `"LRCP"`, `"RLCP"`, `"RPCL"`, `"PCRL"` or `"CPRL"` |
| `component_transform` | `False` | transform components 0 to 2 |
| `tile_size`, `tile_origin` | `None`, `(0, 0)` | the tile grid; without a size, one tile |
| `tile_parts` | `"single"` | `"single"`, `"by_resolution"` or `"by_component"` |
| `progression_volumes` | `[]` | a list of `ProgressionVolume` for every tile |
| `tile_progressions` | `[]` | a list of `(tile, volumes)` for tiles that differ |
| `start_of_packet`, `end_of_packet_header`, `tile_part_lengths`, `packet_lengths` | `False` | write the SOP, EPH, TLM and PLT markers |
| `packet_headers` | `"bit_stream"` | `"bit_stream"`, `"main_header"` or `"tile_part_headers"` |
| `comments` | `[]` | a `str` for text, which ISO/IEC 8859-15 must hold, and `bytes` for binary data |
| `layers` | `None` | one layer, or a kind and a number for each layer |
| `profile` | `None` | `("cinema_2k", (frames, seconds))` or `("cinema_4k", (frames, seconds))`, such as `(24, 1)` or `(24000, 1001)` |
| `part2` | `None` | a `Part2` with [extensions of Part 2](#extensions-of-part-2) |
| `max_threads`, `max_working_bytes`, `max_output_bytes` | `None` | the facade's limits, of which the defaults set none on storage; comments that alone need more output bytes are refused before any is copied |

The kinds of `layers` are `"passes"`, `"bytes"`, `"millibits_per_sample"` and
`"psnr_millidecibels"`, as `("bytes", [20_000, 80_000, None])`. `None` stands
for every coding pass, in all but `"millibits_per_sample"`.

A `profile` sets no other argument. An image or argument that breaks a
constraint of the [profile](general-encode.md#digital-cinema-profiles) raises
`InvalidArgumentError` with its name. `Encoder.max_frame_bytes` and
`Encoder.max_component_bytes` are the sizes that the profile allows at its frame
rate, or `None` without one, and `layers=("bytes", [None])` asks for the best
frame that they have room for.

`Coding(decomposition_levels=5, code_block_size=(64, 64), code_block_style=[],
block_coder="classic", ht_passes=None, precincts=None)` takes sizes in samples,
each a power of two. `code_block_style` lists any of `"bypass"`,
`"reset_contexts"`, `"terminate_each_pass"`, `"vertically_causal"`,
`"predictable_termination"` and `"segmentation_symbols"`. `block_coder` is
`"classic"`, `"high_throughput"` or `"mixed"`, and `ht_passes` of the last two
is `"cleanup"`, the default, or `"refinement"`. `precincts` has one
`(width, height)` for every resolution level, or a list of one for each from
the lowest.

`ProgressionVolume(progression, resolutions=None, components=None,
end_layer=None)` limits a volume to ranges `(first, end)` that leave `end` out.

### A step by its size

`derived_step_for_size(size, bits_per_sample, decomposition_levels)` gives the
`quantization` of a size in sample values, as an `(exponent, mantissa)` tuple:

```python
step = emuella_j2k.derived_step_for_size(0.5, 8, 5)     # (13, 0)
encoder = emuella_j2k.Encoder(quantization=step)
```

The size is that of the finest level, before the gain of the sub-bands there, and
each coarser level has half the size of the one before. Without decomposition it is
that of LL. The step that is given, and written, is that of LL, the nearest there
is. `bits_per_sample` is the precision of the component, or with extensions of Part
2 what `component_depths` gives. A size that no exponent reaches, or that is not
above zero, raises `InvalidArgumentError`.

### Extensions of Part 2

`Part2` says which [extensions of ISO/IEC 15444-2](part2-encoding.md) a raw
codestream uses. Without one, an encode is of Part 1 or Part 15, byte for byte.
A decoder has to know of the extensions, so `encode_file` and an `Mj2Writer`
refuse them. A [JPX file](#writing-a-jpx-file) can hold such a codestream, which
`encode` makes first.

```python
# Splits the image along its rows alone, and rounds less of it to zero.
rows = emuella_j2k.Decomposition(["horizontal"] * 5)
part2 = emuella_j2k.Part2(
    components=[emuella_j2k.Part2Component(decomposition=rows, deadzone=8192)],
)
# Without a split in both directions, each sub-band is given a step.
encoder = emuella_j2k.Encoder(quantization=[(10, 0)] * 6, part2=part2)
codestream = encoder.encode(grey)
```

Every argument is a keyword argument but those shown without one, and what is left
out is as in Part 1.

| Argument of `Part2` | Meaning |
| --- | --- |
| `bypass_start` | the bit-plane, 2, 3 or 4, [where](part2-encoding.md#bypass-start) the code-block style `"bypass"` starts |
| `dc_offsets` | [typed numbers](#typed-numbers), one for each component, that [take the place](part2-encoding.md#dc-offsets) of the level shift |
| `components` | a list of a `Part2Component` for each component of the image, in order |
| `component_stages` | [component stages](#component-stages) |

| Argument of `Part2Component` | Meaning |
| --- | --- |
| `point_transform` | [`"sign_magnitude"`, a `GammaTransform` or a `TableTransform`](part2-encoding.md#point-transforms) |
| `deadzone` | an adjustment of the [deadzones](part2-encoding.md#deadzones) in units of 2^-15, or a list of one for each sub-band |
| `trellis` | `True` for [trellis coded quantisation](part2-encoding.md#trellis-coded-quantisation) |
| `decomposition` | a [`Decomposition`](part2-encoding.md#decompositions) |
| `kernel` | a [`ReversibleKernel` or an `IrreversibleKernel`](part2-encoding.md#kernels) |

- `GammaTransform(exponent=, toe_slope=, threshold=, continuity_a=, continuity_b=,
  coded_bits=)` takes its first five numbers in units of 1/65535. All six are
  required.
- `TableTransform(precision, values, coded_bits, coded_signed=False, minimum=0,
  maximum=2**32 - 1)` has values of `precision` bits for coded values at equal
  distances from `minimum` to `maximum`, in units of 1/(2^32 - 1) of their range.
- `Decomposition(splits, depths=None, structure=None)` has the first split of each
  level, the finest first, and optionally how deep each level splits and the
  splits below the first. A split is `"none"`, `"both"`, `"horizontal"` or
  `"vertical"`. Its `sub_band_gains` is a list with the base-2 logarithm of the
  gain of each sub-band, in the order of the codestream. A list of quantisation
  steps or deadzones has as many entries.
- `ReversibleKernel(steps, starts_odd=False)` has an `(exponent, residue,
  coefficients)` for each lifting step, and `IrreversibleKernel(steps, scale=,
  starts_odd=False)` a list of coefficients for each. The steps are in the order
  of the codestream.

#### Typed numbers

DC offsets, and the arrays and offsets of component stages, are written in the type
that the caller chooses. Give `(kind, values)`, such as `("signed_16", [1, -4])`,
or an array whose items have the type of a kind, in either byte order:

| Kind | Type of numpy | `dc_offsets` | `array` and `offsets` |
| --- | --- | --- | --- |
| `"unsigned_8"` | `uint8` | yes | no |
| `"signed_16"` | `int16` | yes | yes |
| `"signed_32"` | `int32` | no | yes |
| `"float_32"` | `float32` | yes | yes |
| `"float_64"` | `float64` | yes | yes |

The nearest `float32` stands for a number given as `"float_32"`. A number too large
for its kind, a fraction given for a whole number and an array of any other type
are refused, and nothing is converted.

#### Component stages

`component_stages` has a list of `ComponentCollection` for each
[stage](part2-encoding.md#component-stages), in the order in which a decoder
applies them. `ComponentCollection(inputs, outputs, array=None, offsets=None)` has
the numbers of the components that it takes and makes, a weight of each input for
each output, and an offset for each output. An array of two dimensions has a row
for each output; one of one dimension, or a list, has those rows one after another.

`Encoder.decorrelation(image, components, kept)` derives a collection from the
image for some of its components, of which the codestream has `kept`. It returns
the `array`, a `memoryview` of `float32` with those dimensions, the `offsets`, and
the variance of every component before any is left out. The steps of a
quantisation are relative to the depths of the codestream's components, which
`Encoder.component_depths(image)` tells:

```python
found = emuella_j2k.Encoder().decorrelation(image, [0, 1, 2], 3)
collection = emuella_j2k.ComponentCollection(
    [0, 1, 2], [0, 1, 2], found["array"], found["offsets"]
)
part2 = emuella_j2k.Part2(component_stages=[[collection]])
depths = emuella_j2k.Encoder(part2=part2).component_depths(image)
planes = [
    # The exponents follow the depths, so that the steps are alike.
    emuella_j2k.Component(image[..., i], quantization=(depth + 5, 0))
    for i, depth in enumerate(depths)
]
codestream = emuella_j2k.Encoder(part2=part2).encode(planes)
```

`requirements` counts neither the coded bytes nor the marker segments and arrays of
component stages, so give `max_working_bytes` more than its `working_bytes`.

A list here is read once, when the object is made, and may be any iterable. One with
more entries than the facade could admit is refused without reading the rest. An
object does not change afterwards, so that several others may share it. What goes
together is checked by the encode.

### Files

`FileOptions` describes what `encode_file` and `wrap_codestream` write round a
codestream:

| Argument | Default | Meaning |
| --- | --- | --- |
| `color` | required | `"grayscale"`, `"srgb"`, `"sycc"`, `"unspecified"`, `("restricted_icc", profile)`, `("any_icc", profile)` or, in a JPH file, `("parameterized", (primaries, transfer, matrix, full_range))` with [code points](colour-code-points.md) of Rec. ITU-T H.273 |
| `format` | `"jp2"` | `"jp2"` or `"jph"` |
| `palette` | `None` | a `Palette` |
| `channels` | `[]` | `(channel, kind, association)` for every channel, or nothing where the channels are the colours in order |
| `capture_resolution`, `display_resolution` | `None` | dictionaries as `Decoder.info` gives them |
| `metadata` | `[]` | boxes in the file's order: `("xml", document)`, `("uuid", id, data)`, `("uuid_info", ids, url)` and `("intellectual_property", data)` |
| `header` | `None` | `(width, height, [(precision, signed), ...])` that the codestream must agree with |

The kind of a channel is `"color"`, `"opacity"`, `"premultiplied_opacity"`,
`"application_defined"` or `"unspecified"`. Its association is the number of a
colour, from 1, `"image"` or `None`. A UUID is a `uuid.UUID` or 16 `bytes`, and
other contents of boxes are `bytes`.

`Palette(columns, entries, mapping)` takes the precision and sign of each
column, as `(8, False)`; entries with one value for each column; and the source
of each channel, which is `(component, column)` or the number of a component
that the palette does not change.

```python
options = emuella_j2k.FileOptions(
    "srgb",
    channels=[
        (0, "color", 1),
        (1, "color", 2),
        (2, "color", 3),
        (3, "opacity", "image"),
    ],
    metadata=[("xml", b"<title>An example</title>")],
)
file = encoder.encode_file(rgba, options)
```

### Threads and cancellation

A call first checks the image's description and the encoder's parameters,
`max_working_bytes` included. It then copies the arrays while it holds the
global interpreter lock, and encodes the copy without that lock. `encode_file`
checks its `FileOptions` against the image after the copy, before it encodes.
Other threads run meanwhile, may change the arrays and may share the encoder. The
copy is as large as the arrays. A Boolean sample array with a true value
stored as a byte other than 1 also needs a temporary copy of that array while
its samples are converted to 0 and 1. Neither copy counts towards `max_working_bytes`.

`CancelFlag().cancel()`, from another thread, stops the encodes that were given
the flag: each soon raises `CancelledError`. Python handles signals between
calls, so an interrupt from the keyboard waits for the encode to end.

## JPIP

[JPIP](jpip.md) lets a program view a part of a large image after only the data for
that part has come. `JpipServer` offers images, and `JpipClient` fetches from this or
another server. Both are those of
[`emuella-jpip-http`](../crates/emuella-jpip-http/README.md), over plain HTTP.

```python
images = {"harbour.jp2": pathlib.Path("harbour.jp2"), "chart": chart_bytes}
with emuella_j2k.JpipServer(images) as server:
    with emuella_j2k.JpipClient(server.url("harbour.jp2")) as client:
        window = {"region": (7000, 2000, 900, 600), "reduce": 1}
        report = client.fetch(**window)
        image = client.decode(**window)         # equal to a decode of the file
        pathlib.Path("mole.jp2").write_bytes(client.image())
```

### Networks

**Only programs on the same machine can reach a server**, unless `address` is
another than `"127.0.0.1"`. There is no encryption, no authentication and no limit on
what one client takes. Everyone who can reach the port can see every image that the
server has. To serve others, put a reverse proxy in front of it that has all of
these. A client does not check that a server is the one that was meant, and what comes
is not encrypted. It takes every server to be hostile, and a server every client:
see [the server](jpip.md#whom-it-answers) and [the client](jpip.md#safety).

### The client in Python

`JpipClient(url, *, stream="jpp", **limits)` is a client for one image. The URL is
like `http://host:port/name`. `stream="jpt"` asks for data by tiles instead of
precincts. Nothing is sent before the first fetch.

| Member | What it does |
| --- | --- |
| `fetch(...)` | Fetches what a window needs and is not there yet, and returns a report |
| `fetch_headers(*, timeout=None, cancel=None)` | Fetches the headers alone, and returns a report |
| `image(*, codestream=False)` | The JP2 or JPH file, or the raw codestream, of what has come, as `bytes`. `codestream=True` gives the codestream of a file too |
| `decode(...)` | Decodes what has come, with the arguments and results of [`Decoder.decode`](#requests). It asks the server for nothing |
| `image_size` | The width and height of the whole image, or `None` before the headers have come |
| `bytes_received`, `bytes_held` | All bytes read by fetches, including failed calls, and the image bytes currently in the cache |
| `url`, `limits` | What the client was made with |
| `forget()` | Drops what is held. The next fetch starts from nothing |
| `close()` | Drops the cache and tells the server to end the session, waiting no longer than for a connection. `bytes_held` becomes zero. The last `image_size` and `bytes_received` remain available. A `with` block closes the client, which cannot be used again |

`fetch` takes `region`, `reduce`, `components` and `max_quality_layers` as `decode`
does, and refuses what the image has not with the same exception, before it asks for
it. A tile is fetched by its region. A decode of a window is equal to a decode of the
original once the same window, or a larger one, has come whole. Otherwise what is
missing is as it would be with fewer quality layers, so a decode shows a lower quality
there, and does not fail. A few images can be read only with the header of every tile.
A decode of a region of one raises `JpipIncompleteError` until a fetch without `region`
has brought them all. These arguments say how to fetch:

| Argument | Default | Values |
| --- | --- | --- |
| `max_bytes` | `None` (all) | end when about this many bytes have come, with HTTP and headers. The same call goes on from there |
| `step` | 1,048,576 | bytes that one request asks for, of 1,024 to 134,217,728 |
| `timeout` | `None` | seconds for the whole call. Without it only [each request](#limits-of-both) has a limit |
| `cancel` | `None` | a `CancelFlag` |

The report is a dictionary:

| Key | Value |
| --- | --- |
| `complete` | whether all of the window has come |
| `end` | why the server ended its last answer: `"window_done"`, `"image_done"`, `"window_change"`, `"byte_limit"`, `"quality_limit"`, `"session_limit"`, `"response_limit"`, `"unspecified"` or `"reserved"` |
| `bytes`, `requests` | response bytes read and complete HTTP requests written during this call, including retries |
| `window` | what the server gives, or `None` if the headers left no bytes for it: the `frame_size` of the whole image at the resolution, the `offset` and `size` of the region in it, `components` as pairs of a first and a last one, `max_quality_layers`, and `as_asked`, which is false where the server chose otherwise |

Both [counts](jpip.md#sessions-and-lost-connections) include header fetches,
partial replies on lost connections and a final exchange where the remaining
budget was too small for another message. The next call counts only its own
traffic. Closing the session adds nothing to these counts.

Where a component transform may join the first three components, a fetch of one
brings them all.

### The server in Python

`JpipServer(images, *, address="127.0.0.1", port=0, hosts=[], ids=None, **limits)`
runs from its construction. `images` is a dictionary of names, with a path or the
`bytes` of each. [What can be served](jpip.md#targets) is a raw codestream or a JP2 or
JPH file. Bytes are copied. A file is read as clients need it, and one that is
written to afterwards gives errors instead of a mixture. `port=0` leaves the choice of
the port to the system.

| Member | What it does |
| --- | --- |
| `address` | The IP address and port on which it listens |
| `url(name)` | The URL of an image |
| `names`, `limits` | What the server was made with |
| `running` | Whether it has not been stopped |
| `stop()` | Stops it. Answers that are under way have `stop_time` to end, and all connections and threads are gone when this returns |

It also stops at the end of a `with` block, when nothing refers to it any more, and
when the interpreter ends. In a [process that `os.fork` made](#waits-threads-and-interrupts),
the server is not running, and that of the first process goes on.

`hosts` are names under which clients may reach the server, besides `localhost` and
IP addresses. A request for any other is refused. `ids` maps names of images to what
clients [know their bytes by](jpip.md#targets). It must change whenever the bytes do.
Without it a server makes one from the contents of bytes, and from the name, length
and times of a file.

### Limits of both

Limits are keyword arguments of the constructors, and `limits` has each with its
number. Times are in seconds. Another name raises `TypeError`. Those of the client,
[with these defaults](jpip.md#safety), are:

- `connect_time`, `read_time` and `fetch_time`, which is for each request with every
  attempt, `attempts`, and `pause` between them;
- `head_bytes`, `headers`, `entries` and `response_bytes` of an answer;
- `cache_bytes`, `cache_bins` and `cache_ranges`, and `bin_bytes` of one data-bin;
- `image_bytes`, `image_packets`, `image_packet_state`, `image_boxes`,
  `image_header_bytes`, `image_markers` and `image_tile_parts` of what `image` makes.

Those of the server, [with these](jpip.md#limits-of-the-server), are:

- `connections`, `requests` on one of them, `head_bytes`, `headers`, `body_bytes`,
  `query_bytes` and `query_entries`;
- `idle_time`, `request_time`, `queue_time`, `write_time`, `response_time` and
  `stop_time`;
- `sessions`, `session_channels`, `session_waiting`, `session_bins`,
  `session_capabilities`, `session_idle_time` and `session_time`;
- `message_bytes`, `response_bytes` and `response_steps` of a response, and
  `index_bytes` and `indexing` for the packets of tiles;
- `image_boxes`, `image_box_bytes`, `image_header_bytes`, `image_markers` and
  `image_tile_parts` of each image.

### Waits, threads and interrupts

Every call that waits does so without the global interpreter lock. Ctrl+C ends a
wait within about a twentieth of a second, as do a `CancelFlag` and the end of
`timeout`, also while the client looks up a host or connects. The request may take a
little longer to end behind the scenes, and the next call waits for that. What had
come is kept. A second Ctrl+C ends the `close` of a `with` block in the same way.

Threads may share a client. Its calls then follow one another, but its properties
answer at once and tell how far a fetch is. For fetches at the same time, give each
thread its own client. A server has threads of its own, which never run Python.

Clients and servers belong to the process that made them. In one that `os.fork` made
of it, as `multiprocessing` does by default on Linux before Python 3.14, every fetch
and decode of such a client raises `InvalidArgumentError`, and its `close` and the
`stop` of a server do nothing. Make another client there. A process that `os.fork`
made while a server ran keeps its port taken for as long as it runs itself.

## Exceptions

Every refusal raises a subclass of `emuella_j2k.J2kError`, itself an
`Exception`. The binding maps the facade's error variants generically:

| Exception | Facade `J2kError` variants |
| --- | --- |
| `InvalidArgumentError` | `InvalidParameter`, `BufferTooSmall`, and arguments that have no spelling in the facade, such as an unknown `mode` or `progression` |
| `SampleRangeError`, an `InvalidArgumentError` | `SampleOutOfRange` |
| `LayerTargetError`, an `InvalidArgumentError` | `LayerTargetTooSmall`, `LayerTargetTooHigh` |
| `InvalidInputError` | `InvalidInput`, `TruncatedInput`, and a damaged [ICC profile](#colour-conversion) |
| `UnsupportedError` | `Unsupported` |
| `SourceError` | `Source` |
| `ResourceLimitError` | `LimitExceeded` |
| `AllocationFailedError`, a `ResourceLimitError` | `AllocationFailed`: [storage that could not be had](error-handling.md#storage-that-cannot-be-had), rather than a limit that the caller can raise. A copy of an encoder's arrays or of those of `Part2` that Python cannot have storage for raises its own `MemoryError`, and a file object that cannot have it for its `read` is a `SourceError` |
| `CancelledError` | `Cancelled` |
| `InternalError` | `InternalInvariant` and any other variant |

`UnsupportedError.feature` defaults to `None` on the class and on exceptions
constructed by the application. When the binding raises this exception it
sets `feature` on that instance. The refused category is one of `"input_format"`,
`"output_format"`, `"container_box"`, `"marker_segment"`,
`"progression_order"`, `"wavelet_transform"`, `"entropy_coder"`,
`"color_model"`, `"component_layout"`, `"partial_decode_mode"`,
`"incremental_input"` or `"other"`. Rendering a JPH file with any-ICC colour
(`METH` 3) without `any_icc_profile`, for example, raises `UnsupportedError`
with feature `"color_model"`. So does an [ICC profile](#colour-conversion) that is
not converted.

`SampleRangeError` has the attributes `component`, `x` and `y`.
`LayerTargetError` has `layer`, counted from 0, `target`, and either `needed`,
the bytes that the layer's headers take, or `reached`, the ratio that it has
with every coding pass; the other is `None`.

Wrong Python types, such as a `str` input or a region of three values, raise
`TypeError` or `ValueError` before reaching the facade, and an integer that no
such parameter could hold raises `OverflowError`. Examples include a negative
coordinate in `region=(-1, 0, 1, 1)` and `reduce=300`. A number within a list
or an array of [Part 2](#extensions-of-part-2) that its type cannot hold raises
`InvalidArgumentError` with the name of the list. The message of a `TypeError` for
an argument need not name it: from Python 3.11 a note on the exception does, which
a traceback shows, and Python 3.10 has no notes.

A [JPIP](#jpip) client or server that fails raises a subclass of `JpipError`, itself a
`J2kError`:

| Exception | When |
| --- | --- |
| `JpipConnectionError` | There is no connection, or it was lost, after every attempt |
| `JpipTimeoutError`, a `JpipConnectionError` | The time for a connection, for more of an answer or for the call is over |
| `JpipStatusError` | The server refused the request or sends the client elsewhere. `status` is the number of its answer, such as 404 |
| `JpipProtocolError` | The answer breaks the rules, in the `part` `"http"`, `"header"` or `"message"` |
| `JpipLimitError` | The answer goes over a limit, or a thousand requests brought too little |
| `JpipCacheFullError`, a `JpipLimitError` | There is no room for more. `forget` makes some |
| `JpipChangedError` | The image on the server is another now. What was held is gone, and the next fetch is of the new one |
| `JpipStalledError` | The server brings nothing new although the window is not complete. `end` is its reason, as in a report |
| `JpipIncompleteError` | Too little has come to make an image of |
| `JpipCatalogueError` | An image cannot be served. `name` is its name, and `__cause__` the exception of the codec or the system |
| `JpipServerError` | The server cannot listen on its address |

What a client makes of the data raises the exceptions of the table above, as do a URL,
an argument or a use after `close` that makes no sense, with `InvalidArgumentError`,
and a `CancelFlag`, with `CancelledError`.

A write of an [`Mj2Writer`](#writing-a-motion-jpeg-2000-file) that fails raises
the `OSError` of the system or the exception of the file object, not a `J2kError`.

## Boundaries

The binding offers no caller-owned output or allocation callbacks. `Decoder`
holds the whole input in memory and cannot be cancelled.

`Encoder` takes whole arrays and returns whole `bytes`: it neither reads an
image nor writes to a path or file object in parts. It writes raw codestreams, JP2
and JPH files. `write_jpx` returns a whole file too. `Mj2Writer` alone writes to a
path or file object, a frame at a time, and `Mj2Movie` holds a whole file.
[JPX and Motion JPEG 2000 in the adapters](adapters.md) says what the binding
leaves out. Of the facade's older encoders of fixed profiles, `Htj2kCodec` alone
calls any.

## Versions of Python

The package needs CPython 3.10 or later. The tests of the binding pass on 3.10,
3.11, 3.12, 3.13 and 3.14, and [hosted CI](testing.md#versions-of-python) runs
them on each. Behaviour is the same on all of them, but for the
[notes of a `TypeError`](#exceptions).

One wheel for each system serves every version, because the extension uses only
the stable ABI of Python 3.10, the `abi3` in the wheel's name. This was chosen over
a wheel for each version because all the tests pass on it and it costs nothing
that could be measured. On x86-64 Linux with Python 3.13, calls that mostly
convert Python objects took within about 10 per cent of the time that they take in a
build for that version alone, and decoding took the same. It follows that:

- a build with any supported Python gives an extension that all of them load;
- a later Python should load it too, which nothing has tested yet;
- the extension cannot use what the stable ABI of 3.10 lacks, such as the buffer
  protocol of the C API, and code that tries does not compile; and
- free-threaded builds of Python and PyPy do not accept the wheel. Neither is
  tested or supported.

## numpy

The package metadata requires [numpy](https://numpy.org) 1.21.2 or later, so an
installer brings numpy with the package, or keeps the one that is there if it is
new enough. There is no upper bound. That version is the first with a wheel for
Python 3.10, on Linux; the first for Windows is 1.21.3. The same build of the
extension serves numpy 1 and 2, and passes the same tests with both.

With nothing else to limit it, an installer takes the newest version that supports
its Python. Where a program has to keep an older one, these are the first with
wheels, which hosted CI tests:

| Python | First numpy with wheels | Last numpy that supports it |
| --- | --- | --- |
| 3.10 | 1.21.2, and 1.21.3 on Windows | 2.2 |
| 3.11 | 1.23.2 | 2.4 |
| 3.12 | 1.26.0 | |
| 3.13 | 2.1.0 | |
| 3.14 | 2.3.2 | |

numpy is not bundled: no file of it is in the wheel or the source distribution,
and whoever installs it receives its licence files with it. numpy itself is under
BSD-3-Clause, and the metadata of its recent releases gives the expression
`BSD-3-Clause AND 0BSD AND MIT AND Zlib AND CC0-1.0`. Its binary wheels also
contain libraries under further licences: OpenBLAS and LAPACK under forms of the
BSD licence, and the GCC runtime under the GPL with the GCC runtime exception.
Many wheels for x86-64 Linux, from 1.21.2 to 2.4, have libquadmath too, under
LGPL-2.1-or-later, and that of 1.21.2 has zlib, under the zlib licence. The licence
files in each wheel give the details for that wheel, but those of 1.21.2, 1.23.2 and
1.26.0 do not name libquadmath.

The `numpy` crate that the package's `THIRD_PARTY_DEPENDENCIES.md` lists is
another work, the Rust bindings to numpy, which the extension does contain.

## Tests

`sh scripts/check-python-binding.sh`, part of the canonical gate, builds the
extension, runs the `python_binding_fixtures` example of
`emuella-j2k-test-support` and runs the tests in
`crates/emuella-j2k-python/tests`. The tests import the built module, check
representative signatures and keyword defaults and exercise cancellation,
retry, typed exceptions and independent NumPy storage. Signed 8-bit and
16-bit planes round-trip through the binding. Both byte orders of encoder
input are covered. The Rust unit test
`packed_samples_follow_the_declared_byte_order` supplies synthetic packed
samples in both byte orders to the decoder's conversion routine.

For decoding, the example writes the project-authored general-path and
container inputs that the C ABI tests also use, with the facade's inspection,
descriptions, refusals and packed planes. The tests require the binding to
answer every request as the facade does and to return arrays equal to the
facade's planes, and check damaged input and invalid requests. The same tests
compare rendered descriptions with the facade and decoded channels, including
an off-grid sYCC region at full and reduced resolution and RGBA with 8-bit
colours and 12-bit opacity. A synthetic file
with an ICC profile covers the arguments that render it and parts of it.

`SourceDecoder` answers the requests of raw codestreams from paths, from memory
and from a file object whose reads are short, as the facade's `SourceDecoder`
answers them, and `SourceFileDecoder` answers those of files as the facade's
does. Other tests count the bytes that a request reads, share a file object
between threads, and make a file object fail, shrink, interrupt, cancel or use
the decoder that is reading it. Metadata is read from the files that the binding
writes, and refused where it is damaged or exceeds a limit.

For the conversion of colours, the example writes in `colour/colour.json` profiles
of every kind that the tests of `emuella-j2k-icc` build, and that crate's header
fields, numbers and refusals for them, under every intent, with and without
black-point compensation. The tests require the same numbers to the last bit and the
same refusals, for these and for profiles with a byte changed or the end cut off.
Others give arrays of every layout, refuse every kind of argument, use the
interpreter while an array is converted, and end a long conversion with a signal.

The JPIP client and server run against each other and against `serve` and `fetch` of
the command-line program, in both forms of stream, and each window that comes must
decode as it does from the original. Servers that refuse, break the rules, send too
much, too little or nothing at all must give the exception for that. A flag, an
interrupt and the end of a time must end a wait, and servers must stop with
connections open, at the end of a block, at the end of the interpreter and not in a
process that was forked. All of this is on the loopback interface, on ports that the
system chooses.

For encoding, the example writes the samples of images made from arithmetic,
the arguments of each call and the facade's answer to the same request. The
tests require equal bytes for every type, byte order, arrangement, region and
parameter, and equal messages for refusals. They make those arrays with
`memoryview` and `ctypes`, and one encodes where numpy cannot be imported. Others
give the same arrays with other strides, made with numpy, and require the
decoder to return what was encoded.

For Part 2, the example writes in `part2_encoding.json` the encodes of the C ABI
tests, with each extension alone and with several together, and every refusal. The
tests require the facade's bytes, requirements, depths, refusals and JPX files,
with numbers from lists and from arrays, and the samples that the facade's decoder
gives. Others give numbers that no type holds, arrays of other shapes and lists
that never end.

For JPX, the example writes files of the project's own, whole and with a rule of
the text broken in each way that the reader knows, and the facade's answers in
`jpx.json`. The tests require equal descriptions, codestreams, layers and
pictures, and the same refusals, one after some pictures included. Others share a
file and an iterator between threads, keep the limits, cut files short and change
their bytes. For writing, they describe those files again, by hand and from what
reading gives, and require the same bytes.

For Motion JPEG 2000, the example writes the files of the C ABI tests and the
facade's answers in `mj2.json`: the movie, every track and sample, what is shown
at a row of times, and each picture of each frame, whole and in part. The tests
require the same, and make the calls that `mj2.json` lists to write the same bytes
to a file object and to a path. Others cut files short and change their bytes,
refuse every kind of argument, stop a frame, let two threads use one writer, and
make a file object take parts, fail, answer nonsense or call its writer. After
each way that a file can end, the folder of its path must hold the finished file,
or what it held before.

The script fails if the interpreter has no numpy, and skips no comparison. Set
`PYTHON` to choose the interpreter, or name several as arguments to run the tests
on each with the one build; the
[testing guide](testing.md#versions-of-python) says what hosted CI uses.
