# JPX and Motion JPEG 2000 in the adapters

The [Rust facade](rust-api.md) reads and writes [JPX](jpx.md) and
[Motion JPEG 2000](motion-jpeg-2000.md) files. This page gives the name that each
of its operations has in the [C interface](c-abi-safety-contract.md), the
[Python binding](python-binding.md), the [command line](command-line.md) and the
[WebAssembly package](wasm.md), and what each leaves out.

A name in *italics* is settled and not built yet: calling it is not possible.
Everything else is there now. A dash is what an adapter leaves out, for the
reason that follows the table.

All four call the facade and add no codec behaviour. A default, a limit and a
refusal is that of the facade, whichever way it is asked for.

## Which reader reads a file

A JPX file can also be a JP2 file: its File Type box then lists both `jpx ` and
`jp2 `. The entry points for JP2 and JPH files read it as the JP2 file that it
is. They give its first image, and they do not say when it
[breaks a rule](jpx.md#departures) of JPX. The JPX reader gives everything in it,
with the list of rules that it breaks. No adapter chooses for its caller: the
JPX reader is always asked for by name.

A file that breaks a rule can still be read, and its samples are then given with
the list. An adapter tells of the list without being asked:

- C puts the number of departures in the description that opening a file fills in;
- Python issues a `JpxDepartureWarning` when a file is opened;
- the command line writes each to standard error; and
- WebAssembly has `departures` in the description of the file.

## Reading JPX files

| Facade | C, `emuella_j2k_` | Python | Command line | WebAssembly |
|---|---|---|---|---|
| `read_jpx` | `jpx_file_create_positioned` | `JpxFile(data)` | `info --jpx` | `new JpxFile(bytes)` |
| `JpxLimits` | `JpxFileOptionsV0` | `max_boxes`, `max_bytes` | `--max-boxes` | `maxBoxes`, `maxBytes` |
| `JpxFile::departures` | `jpx_file_departure` | `departures` | standard error, and `departures` of `info` | `departures` |
| `brand`, `requirements`, `layer_count`, `composition`, `extensions` and the other fields that describe the whole | `jpx_file_info` and one function for each list | `info` | `info` | `info` |
| `codestreams`, `image_header`, `component_format`, `palette`, `component_mapping` | `jpx_file_codestream` | `codestream(index)` | `info` | `codestream(index)` |
| `layer_codestreams`, `color_specifications`, `channel_definitions`, `opacity`, `registration`, `resolution`, `pixel_formats` | `jpx_file_layer` | `layer(index)` | `info` | `layer(index)` |
| `JpxInstructionSet::instruction` | `jpx_file_instruction` | `instructions(set)` | `info` | `instructions(set)` |
| `metadata` | `jpx_file_metadata` | `metadata()` | `info` | `metadata()` |
| `entities` | `jpx_file_entities` | `entities(index, repetition)` | – | `entities(index, repetition)` |
| `read_jpx_codestream` | `jpx_file_read_codestream` | `read_codestream(index)` | `decode --codestream N` | `readCodestream(index)` |
| `decode_jpx_layer` | `jpx_file_decode_layer` | `decode_layer(index)` | `decode --layer N` | `decodeLayer(index)`, `decodeLayerRgba(index)` |
| `compose_jpx`, `compose_jpx_thread` | `jpx_frames_create` | `compose(thread)` | `decode --frame N` or `--frame all`, `--thread N` | `compose(thread)` |
| `JpxFrameLimits` | `JpxFrameOptionsV0` | `max_frame_instructions`, `max_frame_samples`, `max_held_samples` | – | the same in camel case |
| `JpxFrames::next` | `jpx_frames_next` | iteration, a `JpxFrame` each | one file for each picture | iteration, or `nextRgba()` |
| `JpxFrames::pause`, `JpxPausedFrames::resume` | – | – | – | – |

What is left out of reading:

- **Pausing.** An adapter uses it and does not offer it. `JpxFrames` borrows the
  file, which no object of these languages can do. The iterator of Python and of
  WebAssembly keeps the bytes and a `JpxPausedFrames`, reads the boxes again when
  the next picture is asked for, and goes on from there. It holds one picture, and
  the layers that a later one uses again. It can be dropped at any time, and two
  of one file do not know of each other. The frames of C do the same.
- **The headers as they are in the file.** `default_codestream_header`,
  `codestream_headers`, the same of layers, and `JpxLayerExtension`'s own have
  what each box says, before the defaults are filled in. An adapter gives what
  applies to a codestream or a layer, which is what a reader needs, and the
  number of headers that an extension has.
- **`entities` on the command line.** `info` prints the numbers of a list as
  they are in the file, with the repetitions of the extension that it is in.
- **`max_frame_instructions` and the other limits of a picture on the command
  line.** The defaults hold, and `--max-output-samples` bounds each layer and
  picture.
- **The times of a picture on the command line.** `decode --frame` writes the
  pictures alone. `info` gives the instructions and the ticks that they follow
  from.
- **Regions, reductions, components and quality layers.** `decode_jpx_layer`
  renders whole layers and refuses a request for less, so the adapters do not take
  one. A codestream that is read by itself decodes in every way that a raw one
  does.
- **Cancellation.** No JPX operation of the facade can be cancelled, so none of an
  adapter can. A program can stop between pictures, and the limits bound the
  work of one.
- **Reading as needed.** `read_jpx` takes the whole file. Python and WebAssembly
  take its bytes, and the command line reads it whole. C reads it from a
  callback once, when the file is opened.

Reading the boxes again for each request takes time in proportion to their number,
not to the size of the codestreams. `max_boxes` bounds it.

## Writing JPX files

| Facade | C, `emuella_j2k_` | Python | Command line | WebAssembly |
|---|---|---|---|---|
| `write_jpx` | `jpx_write` | `write_jpx(contents)` | `encode` to `.jpx` | `writeJpx(contents)` |
| `write_jpx_into` | – | – | – | – |
| `JpxContents` and the types in it | `JpxContentsV0` and an array for each list | `JpxContents`, and the dictionaries that reading gives | options for layers, times and metadata | an object, as reading gives it |

`write_jpx_into` writes in a buffer of the caller. The adapters return a file in
storage of their own, as they do for JP2 files. All of them count at most
1,048,576 entries of lists in a description, and 32 groups of codestreams in one
another. What the command line can describe is for
[its options](command-line.md#several-pictures) to say: a file of every kind is
for a program to write.

## Motion JPEG 2000

| Facade | C, `emuella_j2k_` | Python | Command line | WebAssembly |
|---|---|---|---|---|
| `Mj2Movie::read`, its fields | `mj2_movie_create_positioned`, `mj2_movie_info` | `Mj2Movie(data)`, `info` | *`info`* | *`new Mj2Movie(bytes)`, `info`* |
| `Mj2Movie::track`, the fields of a track, `sample_count`, `sample_duration` | `mj2_movie_track` | `track(id)` | *`info`, `--track ID`* | *`track(id)`* |
| `Mj2Track::sample`, `samples_from` | `mj2_movie_sample`, `mj2_movie_copy_samples` | `sample(track, index)`, `sample_data(track, first, count)` | *`decode` of an audio track* | *`sample(track, index)`, `sampleData(track, first, count)`* |
| `Mj2Track::sample_at` | `mj2_movie_sample_at` | `sample_at(track, time, timescale)` | *`decode --time T`* | *`sampleAt(track, time, timescale)`* |
| `Mj2Track::frame`, `frames_from`, `Mj2Frame::decode` | `mj2_movie_decode` | `decode(track, index)` | *`decode --frame N`* | *`decode(track, index)`* |
| `Mj2Frame::decode_partial`, `decode_rendered_partial` | the same, with a region and a reduction | the same | *`--region`, `--reduce`* | *the same* |
| `Mj2Writer::new`, `add_video_track`, `add_audio_track` | `mj2_writer_create`, `mj2_writer_add_video_track`, `mj2_writer_add_audio_track` | `Mj2Writer`, `add_video_track`, `add_audio_track` | *`encode` to `.mj2`* | *`Mj2Writer`, `addVideoTrack`, `addAudioTrack`* |
| `write_frame`, `encode_frame`, `write_audio` | `mj2_writer_write_frame`, `mj2_writer_encode_frame`, `mj2_writer_write_audio` | `write_frame`, `encode_frame`, `write_audio` | *`encode`, without audio* | *`writeFrame`, `encodeFrame`, `writeAudio`* |
| `set_edits`, `finish` | `mj2_writer_set_edits`, `mj2_writer_finish` | `set_edits`, `finish` | *`encode`, without edits* | *`setEdits`, `finish`* |

What will be left out:

- **`samples_from` and `frames_from` as iterators.** A sample is found by its number
  in any order, so a caller counts. The bytes of many can be had in one call.
- **The codestreams of a frame by themselves.** The bytes of its sample have them,
  in the boxes that the file has.
- **Audio and edits from the command line.** It has no audio input, and a list of
  edits is for a program to write.
- **Decoding of audio.** The facade gives and takes the samples as they are.
