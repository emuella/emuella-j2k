// The package's TypeScript declarations agree with the module. A TypeScript
// compiler, where the machine has one, checks them as a caller uses them. This
// script needs none for its other checks.
//
// EMUELLA_TSC names a compiler: a `tsc` command, or its JavaScript file.

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  copyFileSync, cpSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  answers,
  declarations,
  fixture,
  load,
  moduleDirectory,
  optionNames,
  run,
  SKIPPED,
} from "./support.mjs";

const codec = await load();

const TSC_OPTIONS = [
  ...["--noEmit", "--allowJs", "--checkJs", "--strict", "--pretty", "false"],
  ...["--target", "esnext", "--module", "esnext", "--moduleResolution", "bundler"],
  ...["--lib", "esnext,dom"],
];

/** The first compiler here that runs, as a command and its arguments. */
function compiler() {
  const given = process.env.EMUELLA_TSC;
  const commands = given
    ? [/\.[cm]?js$/.test(given) ? [process.execPath, given] : [given]]
    : [["tsc"], ["deno"]];
  const found = commands.find(
    ([command, ...rest]) => spawnSync(command, [...rest, "--version"]).status === 0,
  );
  assert.ok(found || !given, `${given} does not run`);
  return found && (found[0] === "deno" ? [...found, "check"] : [...found, ...TSC_OPTIONS]);
}

/** Every property of an interface or option as `null`, but for those `given`. */
const nothing = (name, given) => ({
  ...Object.fromEntries(optionNames(name).map((property) => [property, null])),
  ...given,
});

/** The same of an interface and of those that it extends. */
const inherited = (...names) => Object.assign({}, ...names.map((name) => nothing(name)));

function checkExports(module, types) {
  const declared = types.matchAll(/^export (?:default )?(?:function|class) (\w+)/gm);
  const names = [...declared].map(([, name]) => name).filter((name) => name !== "__wbg_init");
  const actual = Object.keys(module).filter((name) => !["memory", "default"].includes(name));
  assert.deepEqual(new Set(names), new Set(actual));
}

// Both generated files can change together. Keep one small consumer independent
// of their agreement, even on a machine without a TypeScript compiler.
function checkRoundTrip(module, types) {
  assert.equal(typeof module.Decoder, "function", "missing Decoder export");
  const decoder = types.match(/^export class Decoder \{(.*?)^\}/ms)?.[1];
  assert.ok(decoder, "missing Decoder declaration");
  assert.match(decoder, /^ +constructor\(data: ArrayBufferView \| ArrayBufferLike\);$/m);
  assert.match(
    decoder,
    /^ +decode\(options\?: DecodeOptions \| null\): DecodedImage;$/m,
    "decode must accept omitted options and return DecodedImage",
  );
  assert.match(decoder, /^ +free\(\): void;$/m);
  assert.ok(
    /^export function encode\(image: EncodeImage, options\?: EncodeOptions \| null\): Uint8Array<ArrayBuffer>;$/m.test(types),
    "encode must accept omitted options and return bytes",
  );

  const data = new Uint8Array(64).fill(42);
  const bytes = module.encode({ width: 8, height: 8, data });
  const reader = new module.Decoder(bytes);
  let image;
  try {
    image = reader.decode();
  } finally {
    reader.free();
  }
  assert.deepEqual(image.planes, [data]);
}

await run({
  "the private package exports the module and includes the original notices"() {
    const source = join(import.meta.dirname, "..");
    const metadata = execFileSync("cargo", [
      "metadata", "--locked", "--offline", "--format-version", "1", "--no-deps",
    ], { cwd: source, encoding: "utf8" });
    const name = "emuella-j2k-wasm";
    const { version, license } = JSON.parse(metadata).packages.find((p) => p.name === name);
    const manifest = JSON.parse(readFileSync(join(moduleDirectory, "package.json"), "utf8"));
    assert.deepEqual(manifest, {
      name, version, license, private: true, type: "module",
      exports: {
        ".": { types: "./emuella_j2k_wasm.d.ts", default: "./emuella_j2k_wasm.js" },
        "./emuella_j2k_wasm_bg.wasm": "./emuella_j2k_wasm_bg.wasm",
      },
    });

    const licences = "THIRD_PARTY_LICENSES";
    const legal = [
      "LICENSE-APACHE-2.0", "LICENSE-OPENJPH-BSD-2-CLAUSE", "NOTICE",
      "THIRD_PARTY.md", "THIRD_PARTY_DEPENDENCIES.md", licences,
      ...readdirSync(join(source, licences), { recursive: true }).map((file) => join(licences, file)),
    ];
    const generated = [
      "package.json", "emuella_j2k_wasm.js", "emuella_j2k_wasm.d.ts",
      "emuella_j2k_wasm_bg.wasm", "emuella_j2k_wasm_bg.wasm.d.ts",
    ];
    assert.deepEqual(
      readdirSync(moduleDirectory, { recursive: true }).sort(),
      [...generated, ...legal].sort(),
    );
    for (const file of generated) {
      assert.ok(lstatSync(join(moduleDirectory, file)).isFile(), file);
    }
    for (const file of legal) {
      const original = join(source, file);
      const bundled = join(moduleDirectory, file);
      if (lstatSync(original).isDirectory()) {
        assert.ok(lstatSync(bundled).isDirectory(), file);
      } else {
        assert.ok(lstatSync(bundled).isFile(), file);
        assert.ok(readFileSync(bundled).equals(readFileSync(original)), file);
      }
    }
  },

  "the declarations export what the module does"() {
    checkExports(codec, declarations);
  },

  "a caller can encode, decode with defaults and keep the result after free"() {
    checkRoundTrip(codec, declarations);
  },

  "the caller detects a matching rename and a newly required argument"() {
    const { Decoder, ...others } = codec;
    const renamed = { ...others, Reader: Decoder };
    const types = declarations.replace("export class Decoder ", "export class Reader ");
    checkExports(renamed, types);
    assert.throws(() => checkRoundTrip(renamed, types), /missing Decoder export/);
    const required = declarations.replace("decode(options?:", "decode(options:");
    assert.throws(() => checkRoundTrip(codec, required), /decode must accept omitted options/);
  },

  "the module takes every property that the declarations offer"() {
    const samples = new Uint8Array(64);
    const size = { width: 8, height: 8 };
    const block = nothing("BlockSize", size);
    const range = { first: 0, end: 1 };
    const format = nothing("SampleFormat", { precision: 8 });
    const volume = nothing("ProgressionVolume", { progression: "LRCP" });
    const step = nothing("QuantizationStep", { exponent: 9, mantissa: 0 });
    codec.encodeFile(
      nothing("EncodeImageArea", {
        ...nothing("EncodeImageComponents"),
        ...size,
        components: [nothing("EncodeComponent", { samples })],
      }),
      nothing("FileOptions", {
        color: "grayscale",
        palette: nothing("Palette", {
          columns: [format],
          entries: [[1]],
          mapping: [{ component: 0, column: 0 }],
        }),
      }),
      nothing("EncodeOptions", { coding: nothing("Coding", { codeBlockSize: block }) }),
    );
    const image = nothing("EncodeImageArea", {
      ...nothing("EncodeImageData"),
      ...size,
      data: samples,
    });
    codec.encodeRequirements(image, { quantization: step });
    codec.encodeFile({ ...image, height: 4 }, {
      color: "grayscale",
      channels: [
        nothing("ChannelDefinition", { channel: 0, kind: "color", association: 1 }),
        nothing("ChannelDefinition", { channel: 1, kind: "opacity", association: "image" }),
      ],
    });
    codec.encodeRequirements(image, {
      progressionVolumes: [{ ...volume, resolutions: { ...range, end: 6 }, components: range }],
    });
    const profile = { name: "cinema_2k", frameRate: { frames: 24, seconds: 1 } };
    const limits = codec.profileLimits(nothing("CinemaProfile", profile));
    assert.deepEqual(Object.keys(limits), optionNames("ProfileLimits"));
    assert.deepEqual(
      Object.keys(codec.encodeRequirements(image)),
      optionNames("EncodeRequirements"),
    );
    const decomposition = nothing("Decomposition", { splits: ["both"] });
    const lossy = { coding: { decompositionLevels: 1 }, quantization: step };
    const part2 = (given) => nothing("Part2Options", given);
    const component = (given) => nothing("Part2Component", given);
    const gamma = nothing("GammaTransform", {
      kind: "gamma",
      exponent: 0,
      toeSlope: 65535,
      threshold: 0,
      continuityA: 65535,
      continuityB: 0,
      codedBits: 8,
    });
    const pointTransform = nothing("TableTransform", {
      kind: "table",
      precision: 8,
      values: [0, 255],
      codedBits: 8,
    });
    const reversible = { exponent: 0, residue: 0, coefficients: [0] };
    const kernels = [
      nothing("ReversibleKernel", { kind: "reversible", steps: [reversible] }),
      nothing("IrreversibleKernel", { kind: "irreversible", steps: [[0]], scale: 1 }),
    ];
    const collection = nothing("ComponentCollection", { inputs: [0], outputs: [0] });
    const all = [
      component({ pointTransform, decomposition }),
      component({ pointTransform: gamma }),
      ...kernels.map((kernel) => component({ kernel })),
    ];
    // One component is asked for four times, which only the facade refuses.
    assert.throws(() => codec.encode(image, { ...lossy, part2: part2({ components: all }) }), {
      message: /`part2`/,
    });
    codec.encode(image, { ...lossy, part2: part2({ componentStages: [[collection]] }) });
    codec.subBandGains(decomposition);
    const { result } = answers("encode.json").cases.find(({ name }) => name === "jph-profile");
    const [iccProfile] = new codec.Decoder(fixture(result.file)).iccProfiles(nothing("FileBoxOptions"));
    assert.deepEqual(Object.keys(iccProfile), optionNames("FileIccProfile"));
    assert.deepEqual(
      Object.keys(codec.derivedStepForSize(0.5, 8, 5)),
      optionNames("QuantizationStep"),
    );
    const found = codec.decorrelation(image, [0], 1);
    assert.deepEqual(Object.keys(found), optionNames("Decorrelation"));
    codec.encodeFile(
      { ...image, height: 2, data: samples.subarray(0, 48) },
      {
        format: "jph",
        color: { kind: "parameterized", primaries: 1, transfer: 13, matrix: 0, fullRange: null },
      },
      { coding: { blockCoder: "high_throughput" } },
    );
    const at = { x: 1, y: 1 };
    const header = nothing("JpxCodestreamHeader");
    const set = nothing("JpxInstructionSetSource", { instructions: [nothing("JpxInstructionSource")] });
    const written = codec.writeJpx(
      nothing("JpxContents", {
        codestreams: [
          nothing("JpxCodestreamSource", { data: codec.encode(image) }),
          { data: codec.encode(image) },
          // Of the extension.
          { data: codec.encode(image) },
        ],
        defaultCodestreamHeader: header,
        codestreamHeaders: [header, header],
        layerHeaders: [nothing("JpxLayerHeader"), {}],
        defaultLayerHeader: nothing("JpxLayerHeader", {
          colorSpecifications: [{ method: "enumerated", space: 17 }],
        }),
        composition: nothing("JpxCompositionSource", {
          ...size,
          instructionSets: [set],
        }),
        extensions: [
          nothing("JpxLayerExtensionSource", {
            repetitions: 1,
            codestreamHeaders: [header],
            groups: [{ layerHeaders: [{}], instructionSets: [set] }],
          }),
        ],
      }),
    );
    assert.equal(new codec.JpxFile(written).info.composition.repeats, null);
    const opened = new codec.JpxFile(fixture("presented.jpx"), nothing("JpxFileOptions"));
    opened.instructions(0, nothing("JpxInstructionOptions"));
    opened.decodeLayer(0, inherited("JpxLayerOptions", "IccOptions"));
    const frames = opened.compose(
      0,
      inherited("JpxFrameOptions", "JpxLayerOptions", "IccOptions"),
    );
    // What the package gives has the properties that they say, and no others.
    for (const [name, value] of [
      ["JpxFileInfo", opened.info],
      ["JpxInstructionSet", opened.info.composition.instructionSets[0]],
      ["JpxLayerExtension", opened.info.extensions[0]],
      ["JpxInstruction", opened.instructions(0)[0]],
      ["JpxCodestreamInfo", opened.codestream(0)],
      ["JpxSampleFormat", opened.codestream(0).componentFormats[0]],
      ["JpxLayerInfo", opened.layer(0)],
      ["JpxFrame<Image>", frames.next().value],
      ["JpxDeparture", new codec.JpxFile(fixture("minor_version.jpx")).departures[0]],
    ]) {
      assert.deepEqual(new Set(Object.keys(value)), new Set(optionNames(name)), name);
    }
  },

  "a movie has the properties that the declarations offer, and takes them"() {
    const track = nothing("Mj2WriteTrackOptions");
    const movie = nothing("Mj2WriteOptions", { timescale: 25 });
    const video = nothing("Mj2VideoOptions", { ...track, timescale: 25, color: "grayscale" });
    const audio = nothing("Mj2AudioOptions", {
      ...track,
      encoding: "offset_binary",
      channels: 1,
      bitsPerSample: 8,
      sampleRate: 8000,
    });
    const writer = new codec.Mj2Writer(movie);
    assert.equal(writer.addVideoTrack(video), 1);
    assert.equal(writer.addAudioTrack(audio), 2);
    const image = { width: 8, height: 8, data: new Uint8Array(64) };
    const parts = [
      writer.encodeFrame(1, image, 1, nothing("EncodeOptions")),
      writer.writeAudio(2, new Uint8Array(1)),
    ];
    writer.setEdits(1, [
      nothing("Mj2EditSource", { duration: 1, content: "empty" }),
      { duration: 1, content: "media", time: 0 },
    ]);
    parts.push(writer.finish());
    const written = new codec.Mj2Movie(Buffer.concat(parts));
    const options = inherited("DecodeOptions", "RenderOptions", "IccOptions", "Mj2PictureOptions");
    assert.equal(written.decode(1, 0, options).width, 8);
    const { mode: _, ...rendering } = options;
    assert.equal(written.decodeRgba(1, 0, rendering).width, 8);
    const fields = new codec.Mj2Movie(fixture("movies/fields.mj2"));
    const { info } = written;
    const [described] = fields.info.tracks[0].media.descriptions;
    for (const [name, value] of [
      ["Mj2MovieInfo", info],
      ["Mj2TrackInfo", info.tracks[0]],
      ["Mj2Edit", info.tracks[0].edits[0]],
      ["Mj2FrameDescription", described],
      ["Mj2AudioDescription", info.tracks[1].media.descriptions[0]],
      ["Mj2OtherDescription", { format: null }],
      ["Mj2Sample", written.sample(1, 0)],
      ["Mj2Presented", written.sampleAt(2, 0, 1)],
    ]) {
      assert.deepEqual(new Set(Object.keys(value)), new Set(optionNames(name)), name);
    }
  },

  "a TypeScript compiler agrees with the declarations' use"() {
    const command = compiler();
    if (!command) {
      console.log("     NOT CHECKED: there is no TypeScript compiler here, as tsc or deno");
      return SKIPPED;
    }
    const directory = mkdtempSync(join(tmpdir(), "emuella-j2k-wasm-types."));
    try {
      const at = (...names) => join(directory, ...names);
      const source = (...names) => join(import.meta.dirname, "..", ...names);
      cpSync(moduleDirectory, at("package"), { recursive: true });
      for (const name of ["example", "tests"]) {
        mkdirSync(at(name));
      }
      const files = [["tests", "types.mjs"], ["example", "worker.mjs"], ["example", "page.mjs"]];
      for (const names of files) {
        copyFileSync(source(...names), at(...names));
      }
      const [program, ...rest] = command;
      const { status, stdout, stderr } = spawnSync(
        program,
        [...rest, ...files.map((names) => at(...names))],
        { cwd: directory, encoding: "utf8" },
      );
      assert.equal(status, 0, `${stdout}${stderr}`);
      console.log(`     checked by ${command.slice(0, 2).join(" ")}`);
    } finally {
      rmSync(directory, { recursive: true });
    }
  },
});
