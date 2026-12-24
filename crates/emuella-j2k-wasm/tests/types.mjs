// @ts-check
/// <reference lib="dom" />
// The package's TypeScript declarations as a caller meets them. A TypeScript
// compiler checks this file and nothing runs it. Each `@ts-expect-error` is an
// error if the line after it has none.

// @ts-types="../package/emuella_j2k_wasm.d.ts"
import init, {
  Decoder,
  JpxFile,
  Mj2Movie,
  Mj2Writer,
  componentDepths,
  decorrelation,
  derivedStepForSize,
  encode,
  encodeFile,
  encodeRequirements,
  initSync,
  profileLimits,
  subBandGains,
  wrapCodestream,
  writeJpx,
} from "../package/emuella_j2k_wasm.js";

/** @typedef {import("../package/emuella_j2k_wasm.js").Decomposition} Decomposition */
/** @typedef {import("../package/emuella_j2k_wasm.js").EncodeOptions} EncodeOptions */
/** @typedef {import("../package/emuella_j2k_wasm.js").FileOptions} FileOptions */
/** @typedef {import("../package/emuella_j2k_wasm.js").J2kError} J2kError */
/** @typedef {import("../package/emuella_j2k_wasm.js").JpxContents} JpxContents */
/** @typedef {import("../package/emuella_j2k_wasm.js").Mj2VideoOptions} Mj2VideoOptions */
/** @typedef {import("../package/emuella_j2k_wasm.js").Part2Options} Part2Options */

const { memory } = await init();
initSync({ module: new Uint8Array(8) });
/** @type {WebAssembly.Memory} */
const _memory = memory;

export function decoding(/** @type {ArrayBuffer} */ data) {
  using decoder = new Decoder(data);
  const { format, image, container } = decoder.info;
  /** @type {string | undefined} */
  const _format = format;
  /** @type {number | undefined} */
  const _width = image?.width;
  const { planes } = decoder.decode({ mode: "rendered", region: { x: 0, y: 0n, width: 1, height: 1 } });
  /** @type {Uint8Array<ArrayBuffer> | undefined} */
  const _bytes = planes.find((plane) => plane instanceof Uint8Array);
  /** @type {Uint8Array<ArrayBuffer>[]} */
  const _profiles = decoder.iccProfiles({ maxBytes: 1n << 20n }).map(({ profile }) => profile);
  // @ts-expect-error: a misspelt limit
  decoder.iccProfiles({ maxByte: 1 });
  const { data: pixels, width, height } = decoder.decodeRgba();
  // @ts-expect-error: a misspelt mode
  decoder.decode({ mode: "render" });
  // @ts-expect-error: an unknown option
  decoder.decode({ maxThreads: 2 });
  // @ts-expect-error: no data
  new Decoder();
  return [container, new ImageData(pixels, width, height)];
}

export function presenting(/** @type {ArrayBuffer} */ data) {
  using file = new JpxFile(data, { maxBoxes: 1000n });
  /** @type {string[]} */
  const broken = file.departures.map(({ clause, message }) => `${clause}: ${message}`);
  /** @type {bigint} */
  const _mask = file.info.requirements.display;
  /** @type {number | undefined} */
  const _repeats = file.info.composition?.repeats ?? undefined;
  for (const color of file.layer(0).colorSpecifications) {
    // @ts-expect-error: not every colour has a profile
    color.profile;
    if (color.method === "any_icc") {
      /** @type {Uint8Array<ArrayBuffer>} */
      const _profile = color.profile;
    }
  }
  for (const box of file.metadata()) {
    broken.push(box.kind === "label" ? box.text : box.type);
    /** @type {number | null} */
    const _extension = box.place.in === "layer_extension" ? box.place.extension : null;
  }
  const { planes } = file.decodeLayer(0, { anyIccProfile: "perceptual" });
  for (const { image, duration } of file.compose(1n, { maxHeldSamples: 5 })) {
    planes.push(...image.planes);
    // @ts-expect-error: it may be null
    duration.toFixed();
  }
  using frames = file.compose();
  const step = frames.nextRgba();
  // @ts-expect-error: there may be none
  step.value.image;
  if (!step.done) {
    const { data: pixels, width, height } = step.value.image;
    new ImageData(pixels, width, height);
  }
  // @ts-expect-error: layers are rendered whole
  file.decodeLayer(0, { reduce: 1 });
  // @ts-expect-error: no number
  file.codestream();
  return new Decoder(file.readCodestream(0));
}

export function rewriting(/** @type {ArrayBuffer} */ data) {
  using file = new JpxFile(data);
  const [set] = file.info.composition?.instructionSets ?? [];
  /** @type {JpxContents} */
  const contents = {
    codestreams: [{ data: file.readCodestream(0), pieces: [40, 100n] }],
    codestreamGroups: [[{ data }, [{ data }]]],
    defaultLayerHeader: { colorSpecifications: [{ method: "enumerated", space: 17 }] },
    codestreamHeaders: [file.codestream(0)],
    layerHeaders: [file.layer(0)],
    composition: {
      width: 4,
      height: 3,
      repeats: null,
      instructionSets: [{ ...set, instructions: file.instructions(0) }, { instructions: [{}] }],
    },
    metadata: [...file.metadata(), { kind: "contents", type: "xml ", data }],
  };
  /** @type {Uint8Array<ArrayBuffer>} */
  const written = writeJpx(contents);
  // @ts-expect-error: no colour
  writeJpx({ codestreams: [{ data }] });
  // @ts-expect-error: a codestream without its object
  writeJpx({ ...contents, codestreams: [data] });
  // @ts-expect-error: a kind of metadata without its type
  writeJpx({ ...contents, metadata: [{ kind: "contents", data }] });
  return written;
}

export function watching(/** @type {ArrayBuffer} */ data) {
  using movie = new Mj2Movie(data);
  const { timescale, tracks } = movie.info;
  for (const { id, media } of tracks) {
    if (media.kind === "video") {
      for (const description of media.descriptions) {
        // @ts-expect-error: a description of another format has no size
        description.width;
        if ("width" in description) {
          /** @type {Uint8Array<ArrayBuffer>} */
          const _header = description.jp2Header;
        }
      }
      // @ts-expect-error: there may be nothing to show
      movie.sampleAt(id, 0, timescale).sample;
      const shown = movie.sampleAt(id, 5n, timescale);
      if (shown) {
        const { data: pixels, width, height } = movie.decodeRgba(id, shown.sample.index);
        return new ImageData(pixels, width, height);
      }
    }
  }
  // @ts-expect-error: a misspelt picture
  movie.decode(1, 0, { picture: "top" });
  /** @type {Uint8Array<ArrayBuffer>} */
  const _sound = movie.sampleData(2, 0n, movie.track(2).sampleCount);
  // @ts-expect-error: a sample has no bytes of its own
  movie.sample(1, 0).data;
  // @ts-expect-error: no number of a frame
  movie.decode(1);
  return movie.decode(1, 0, { picture: "top_field", mode: "rendered", reduce: 1 }).planes;
}

export function filming(/** @type {ImageData[]} */ pictures, /** @type {Int16Array} */ sound) {
  using writer = new Mj2Writer({ timescale: 600n });
  /** @type {Mj2VideoOptions} */
  const options = {
    timescale: 25,
    color: "srgb",
    fields: "whole",
    cleanAperture: {
      width: [20, 1],
      height: [31, 2],
      horizontalOffset: [-1, 2],
      verticalOffset: [0, 1],
    },
  };
  const video = writer.addVideoTrack(options);
  const audio = writer.addAudioTrack({
    encoding: "twos_complement",
    channels: 2,
    bitsPerSample: 16,
    sampleRate: 48_000,
    language: "eng",
  });
  /** @type {Uint8Array<ArrayBuffer>[]} */
  const file = pictures.map((picture) => writer.encodeFrame(video, picture, 1, { guardBits: 2 }));
  file.push(writer.writeFrame(video, [new Uint8Array(3)], 1n), writer.writeAudio(audio, sound));
  writer.setEdits(video, [{ duration: 5, content: "empty" }]);
  // @ts-expect-error: no colour
  writer.addVideoTrack({ timescale: 25 });
  // @ts-expect-error: one codestream without its list
  writer.writeFrame(video, new Uint8Array(3), 1);
  // @ts-expect-error: no duration
  writer.encodeFrame(video, pictures[0]);
  return [...file, writer.finish()];
}

export function encoding(/** @type {ImageData} */ picture, /** @type {Uint16Array} */ plane) {
  /** @type {EncodeOptions} */
  const options = {
    coding: {
      decompositionLevels: 4,
      codeBlockSize: { width: 64, height: 32n },
      codeBlockStyle: ["bypass", "segmentation_symbols"],
      blockCoder: "mixed",
      htPasses: "refinement",
      precincts: [{ width: 128, height: 128 }],
    },
    quantization: { exponent: 9, mantissa: 0 },
    layers: { kind: "bytes", values: [1000, null] },
    profile: { name: "cinema_2k", frameRate: { frames: 24, seconds: 1 } },
    comments: ["text", new Uint8Array(3), new ArrayBuffer(3)],
    maxWorkingBytes: 2n ** 30n,
  };
  /** @type {FileOptions} */
  const file = {
    format: "jph",
    color: { kind: "any_icc", profile: new Uint8Array(200) },
    channels: [{ channel: 0, kind: "color", association: 1 }],
    metadata: [{ kind: "uuid", id: new Uint8Array(16), data: plane }],
  };
  /** @type {Uint8Array<ArrayBuffer>[]} */
  const files = [
    encode(picture),
    encode({ width: 2, height: 2, components: [plane, { samples: plane, precision: 12 }] }, options),
    encodeFile(picture, file, options),
    encodeFile(picture, { color: "srgb" }, null),
    wrapCodestream(new ArrayBuffer(9), file),
  ];
  /** @type {number} */
  const _working = encodeRequirements(picture).workingBytes;
  const { maxFrameBytes } = profileLimits({
    name: "cinema_4k",
    frameRate: { frames: 24, seconds: 1 },
  });
  // @ts-expect-error: it may be null
  maxFrameBytes.toFixed();

  // @ts-expect-error: both forms of an image
  encode({ width: 2, height: 2, data: plane, components: [plane] });
  // @ts-expect-error: no size
  encode({ data: plane });
  // @ts-expect-error: floating-point samples
  encode({ width: 2, height: 2, data: new Float32Array(4) });
  // @ts-expect-error: a layout of separate components
  encode({ width: 2, height: 2, components: [plane], layout: "planar" });
  // @ts-expect-error: a mask and a rectangle
  encode({ width: 2, height: 2, components: [{ samples: plane, region: { x: 1, mask: null } }] });
  // @ts-expect-error: a misspelt option
  encode(picture, { guardbits: 2 });
  // @ts-expect-error: a misspelt choice
  encode(picture, { progression: "lrcp" });
  // @ts-expect-error: a rate that has no value for every pass
  encode(picture, { layers: { kind: "millibits_per_sample", values: [null] } });
  // @ts-expect-error: no colour
  encodeFile(picture, { format: "jp2" });
  // @ts-expect-error: no file description
  encodeFile(picture);
  // @ts-expect-error: a kind of metadata without its data
  wrapCodestream(plane, { color: "srgb", metadata: [{ kind: "uuid", id: plane }] });
  return files;
}

export function extensions(/** @type {ImageData} */ picture) {
  /** @type {Decomposition} */
  const decomposition = { splits: ["both", "horizontal"], depths: [1, 2], structure: ["none"] };
  const { array, offsets, variances } = decorrelation(picture, [0, 1n], 1);
  /** @type {Part2Options} */
  const part2 = {
    bypassStart: 2,
    components: [
      { pointTransform: "sign_magnitude", trellis: true, decomposition },
      {
        pointTransform: { kind: "table", precision: 8, values: [0, 255n], codedBits: 8 },
        deadzone: [1, 2n],
        kernel: { kind: "irreversible", steps: [[0.5]], scale: 1, startsOdd: true },
      },
    ],
    componentStages: [
      [
        { inputs: [0], outputs: [0, 1], array, offsets },
        { inputs: [2], outputs: [2], offsets: { kind: "signed_32", values: [3n] } },
      ],
    ],
  };
  /** @type {number[]} */
  const numbers = [
    ...variances,
    ...subBandGains(decomposition),
    derivedStepForSize(0.5, 8, 5n).exponent,
    ...componentDepths(picture, { part2 }),
  ];
  // @ts-expect-error: a type that offsets of the image have not
  encode(picture, { part2: { dcOffsets: { kind: "signed_32", values: [1] } } });
  // @ts-expect-error: a fraction as a `bigint`
  encode(picture, { part2: { dcOffsets: { kind: "float_32", values: [1n] } } });
  // @ts-expect-error: a type that arrays have not
  encode(picture, { part2: { componentStages: [[{ ...part2, array: { kind: "unsigned_8" } }]] } });
  // @ts-expect-error: a bit-plane without a start
  encode(picture, { part2: { bypassStart: 5 } });
  // @ts-expect-error: a scale of a kernel that has none
  encode(picture, { part2: { components: [{ kernel: { kind: "reversible", scale: 1 } }] } });
  // @ts-expect-error: a gamma curve without its parameters
  encode(picture, { part2: { components: [{ pointTransform: { kind: "gamma" } }] } });
  return numbers;
}

export function refusal(/** @type {J2kError} */ error) {
  switch (error.name) {
    case "UnsupportedError":
      return error.feature;
    case "SampleRangeError":
      return [error.component, error.x, error.y];
    case "LayerTargetError":
      return [error.layer, error.target, error.needed ?? error.reached];
    default:
      // @ts-expect-error: the others have no feature
      return error.feature;
  }
}
