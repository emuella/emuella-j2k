# JPX, Motion JPEG 2000 and Part 2 in the adapters

The [Rust facade](rust-api.md) reads and writes [JPX](jpx.md) and
[Motion JPEG 2000](motion-jpeg-2000.md) files, and [encodes with the extensions
of Part 2](part2-encoding.md). This page gives the name that each
of its operations has in the [C interface](c-abi-safety-contract.md), the
[Python binding](python-binding.md), the [command line](command-line.md) and the
[WebAssembly package](wasm.md), and what each leaves out.

The [last table](#icc-profiles-and-step-sizes) does the same for the ICC profiles of
JP2 and JPH files and for a quantisation step by its size.

A dash is what an adapter leaves out, for the reason that follows the table.

All four use the facade for these codec operations. Each adapter chooses how to
request them and can impose its own limits. See
[application choices and compatibility](application-api.md) for defaults,
ownership and migration across the interfaces.

## Which reader reads a file

A JPX file can also be a JP2 file: its File Type box then lists both `jpx ` and
`jp2 `. The entry points for JP2 and JPH files read it as the JP2 file that it
is. They give its first image, and only as components where the file has several
codestreams. They do not say when it [breaks a rule](jpx.md#departures) of JPX.
The JPX reader gives everything in it, with the list of rules that it breaks. No
adapter chooses for its caller: the JPX reader is always asked for by name.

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
| `Mj2Movie::read`, its fields | `mj2_movie_create_positioned`, `mj2_movie_info` | `Mj2Movie(data)`, `info` | `info --mj2` | `new Mj2Movie(bytes)`, `info` |
| `Mj2Movie::track`, the fields of a track, `sample_count`, `sample_duration` | `mj2_movie_track` | `track(id)` | `info --mj2 --track ID` | `track(id)` |
| `Mj2Track::sample`, `samples_from` | `mj2_movie_sample`, `mj2_movie_copy_samples` | `sample(track, index)`, `sample_data(track, first, count)` | `decode` of an audio track | `sample(track, index)`, `sampleData(track, first, count)` |
| `Mj2Track::sample_at` | `mj2_movie_sample_at` | `sample_at(track, time, timescale)` | `decode --time T` | `sampleAt(track, time, timescale)` |
| `Mj2Track::frame`, `frames_from`, `Mj2Frame::decode` | `mj2_movie_decode` | `decode(track, index)` | `decode --frame N` | `decode(track, index)` |
| `Mj2Frame::decode_partial`, `decode_rendered_partial` | the same, with a region and a reduction | the same | `--region`, `--reduce` | the same |
| `Mj2Writer::new`, `add_video_track`, `add_audio_track` | `mj2_writer_create`, `mj2_writer_add_video_track`, `mj2_writer_add_audio_track` | `Mj2Writer`, `add_video_track`, `add_audio_track` | `encode` to `.mj2` | `Mj2Writer`, `addVideoTrack`, `addAudioTrack` |
| `write_frame`, `encode_frame`, `write_audio` | `mj2_writer_write_frame`, `mj2_writer_encode_frame`, `mj2_writer_write_audio` | `write_frame`, `encode_frame`, `write_audio` | `encode`, without audio | `writeFrame`, `encodeFrame`, `writeAudio` |
| `set_edits`, `finish` | `mj2_writer_set_edits`, `mj2_writer_finish` | `set_edits`, `finish` | `encode`, without edits | `setEdits`, `finish` |

What is left out:

- **`samples_from` and `frames_from` as iterators.** A sample is found by its number
  in any order, so a caller counts. The bytes of many can be had in one call.
- **The codestreams of a frame by themselves.** The bytes of its sample have them,
  in the boxes that the file has.
- **Audio and edits from the command line.** It has no audio input, and a list of
  edits is for a program to write.
- **Decoding of audio.** The facade gives and takes the samples as they are.

## Part 2 encoding

An encode takes the extensions beside its markers, as the facade does. Without
them it is an encode of Part 1 or Part 15, byte for byte. [Part 2
encoding](part2-encoding.md) says what each parameter means and which are
refused, and an adapter gives the facade's refusal with the parameter's name.

| Facade | C, `EmuellaJ2k…V0` or `emuella_j2k_` | Python | Command line | WebAssembly |
|---|---|---|---|---|
| `GeneralEncodeMarkers::part2`, `GeneralEncodePart2` | `part2` of `EncodeMarkers`, `EncodePart2` | `Encoder(part2=Part2(...))` | options of `encode`, and `--part2 FILE` | `part2` of the options |
| `bypass_start` | `bypass_start`, `BYPASS_START_…` | `bypass_start=2`, `3` or `4` | `--bypass-start 2`, `3` or `4` | `bypassStart: 2`, `3` or `4` |
| `dc_offsets` | `dc_offsets`, an `EncodeNumbers` | `dc_offsets`, a kind and numbers | `--dc-offsets KIND:N,...` | `dcOffsets`, `{kind, values}` |
| `components`, `GeneralEncodePart2Component` | `components`, `EncodePart2Component` | `components=[Part2Component(...)]` | options after `--component N`, and the file | `components: [{...}]` |
| `trellis` | `trellis` | `trellis=True` | `--trellis on` or `off` | `trellis: true` |
| `deadzone`, `Derived` and `Expounded` | `deadzone`, `DEADZONE_…` | `deadzone=n` or `[n, ...]` | `--deadzone N` or `N,...` | `deadzone: n` or `[n, ...]` |
| `point_transform`, `SignMagnitude` | `point_transform`, `POINT_TRANSFORM_…` | `point_transform="sign_magnitude"` | `--point-transform sign-magnitude` | `pointTransform: "sign_magnitude"` |
| `GeneralEncodeGamma` | `EncodeGamma` | `GammaTransform(...)` | `--point-transform gamma:E,S,T,A,B:BITS` | `pointTransform: {kind: "gamma", ...}` |
| `GeneralEncodePointTable` | `EncodePointTable` | `TableTransform(...)` | the file | `pointTransform: {kind: "table", ...}` |
| `GeneralEncodeDecomposition` | `EncodeDecomposition`, `SPLIT_…` | `Decomposition(splits, depths, structure)` | the file | `decomposition: {splits, depths, structure}` |
| `sub_band_gains` | `encode_sub_band_gains` | `Decomposition.sub_band_gains` | – | `subBandGains(decomposition)` |
| `GeneralEncodeReversibleKernel` and its steps | `EncodeKernel`, `EncodeKernelStep` | `ReversibleKernel(steps, starts_odd=...)` | the file | `kernel: {kind: "reversible", ...}` |
| `GeneralEncodeIrreversibleKernel` | the same | `IrreversibleKernel(steps, scale=..., starts_odd=...)` | the file | `kernel: {kind: "irreversible", ...}` |
| `component_stages`, `GeneralEncodeComponentCollection` | `component_stages`, `EncodeComponentStage`, `EncodeComponentCollection` | `component_stages=[[ComponentCollection(...)]]` | the file | `componentStages: [[{...}]]` |
| `general_encode_component_depths` | `encode_component_depths` | `Encoder.component_depths(image)` | – | `componentDepths(image, options)` |
| `general_encode_decorrelation` | `encode_decorrelation` | `Encoder.decorrelation(image, components, kept)` | – | `decorrelation(image, components, kept, options)` |

These hold in all four:

- **Numbers with a type.** DC offsets, arrays and the offsets of a collection are
  written in the type that the caller names, which is `unsigned_8`, `signed_16`,
  `signed_32`, `float_32` or `float_64`. DC offsets have no `signed_32`, and the
  others no `unsigned_8`. A whole number outside its type is refused. The nearest
  number of 32 bits stands for a fraction given as `float_32`.
- **Splits** are `none`, `both`, `horizontal` and `vertical`.
- **A bypass start** is the number of the bit-plane, 2 to 4. Without one the place
  is that of Part 1.
- **`components`** has one entry for each component of the image, in order, or
  none at all.

What is left out of Part 2 encoding:

- **Arrays and depths on the command line.** `encode` does not derive arrays from
  its image, nor say how deep the components of the codestream are. They are for a
  program to ask, which can write the file that the command reads.
- **JP2, JPH and Motion JPEG 2000 files.** The facade refuses the extensions
  there. A [JPX file](#writing-jpx-files) can hold a codestream with them, which is
  encoded by itself first.

## ICC profiles and step sizes

| Facade | C, without `emuella_j2k_` | Python | Command line | WebAssembly |
|---|---|---|---|---|
| `read_file_icc_profiles` | `file_icc_profiles_read` with a source over memory | `read_file_icc_profiles(data)` | `info`, and `decode --icc-profile N` | `Decoder.iccProfiles()` |
| `read_source_file_icc_profiles` | `file_icc_profiles_read` | `read_source_file_icc_profiles(source)` | – | – |
| `Profile` of `emuella-j2k-icc` | – | [`IccProfile(data)`](python-binding.md#colour-conversion) | – | – |
| `GeneralEncodeStep::derived_for_size` | `encode_step_derived_for_size` | `derived_step_for_size(size, bits_per_sample, decomposition_levels)` | `--step SIZE` | `derivedStepForSize(size, bitsPerSample, decompositionLevels)` |

Python alone converts colours apart from an image. The other adapters use a profile
when they render a file.

The command line and a WebAssembly `Decoder` take a JP2 or JPH file whole, so they
have nothing to read on demand. The profiles of a [JPX file](#reading-jpx-files) are
in its description instead, where the command line gives only their size.
