# Documentation

Start with the [README](../README.md) for project status and a first inspection.
The Rust facade is the application-facing API; supported inputs and output
requests remain bounded while the project prepares its first release.

## Choose an operation

- [Application choices and compatibility](application-api.md) compares the
  interfaces, links tested examples and explains changes and migration.
- [Draft 0.1.0 release notes](release-notes-0.1.0.md) give the proposed
  package scope, local installation examples and interoperability limits.
- [Command line](command-line.md) is the guide to the program that prints what a
  file holds, as text or JSON, decodes it to PNM, PGX or PNG files, encodes
  those, and serves and fetches images over JPIP.
- [Rust application API](rust-api.md) maps entry points, options, outputs,
  features and specialised layers, and gives local Rustdoc instructions.
- [Getting started with the Rust facade](getting-started.md) demonstrates
  a self-contained encode, inspection and owned native decode example.
- [Caller-owned output](caller-owned-output.md) executes discovery, checked
  sizing and padded buffer decoding alongside owned output.
- [Structured errors](error-handling.md) executes malformed-input, unsupported
  request and caller-storage failures, explains their different meanings and
  lists requests whose error variant changed.
- [Supported profiles](supported-profiles.md) maps inspection, decoding and
  encoding to containers, component formats, output modes and important limits.
- [Decoder profile contracts](decoding-profiles.md) gives exact admission and
  request boundaries for Part 1 and HTJ2K decoding on the general Part 1 path
  and its domain adapter, and records the retired bounded routes.
- [General Part 1 decode](general-part1-decode.md) records the design, limits
  and staging of the construct-based decode path that serves every decode.
- [Part 2 signalling](part2-signalling.md) lists the ISO/IEC 15444-2 extensions that
  are decoded and those that are refused, what inspection reports of them, and
  the readings chosen where the text is unclear.
- [Part 2 component transforms](part2-component-transforms.md) describes the
  transforms between components that are decoded, their limits, the
  readings chosen and the evidence.
- [Part 2 point transforms](part2-point-transforms.md) does the same for the
  non-linear curves applied to each decoded sample.
- [Part 2 DC offsets, deadzone adjustments and precinct
  lengths](part2-offsets-and-deadzones.md) does the same for those three.
- [Part 2 trellis coded quantisation](part2-trellis-quantisation.md) does the
  same for the full and approximate reconstruction of trellis coded indices.
- [Part 2 arbitrary decomposition](part2-arbitrary-decomposition.md) does the
  same for the splits that DFS and ADS marker segments describe.
- [Part 2 symmetric kernels](part2-symmetric-kernels.md) does the same for the
  wavelet kernels that ATK marker segments describe.
- [Part 2 precinct-dependent quantisation](part2-precinct-quantisation.md) does
  the same for QPD and QPC marker segments and the wide SOT.
- [Part 2 bypass start](part2-block-coder.md) does the same for the bit-plane at
  which the arithmetic coding bypass starts.
- [Part 2 visual masking](part2-visual-masking.md) does the same for the
  expansion of coefficients by their neighbourhood.
- [Part 2 encoding](part2-encoding.md) gives the model by which the general encoder
  writes extensions of ISO/IEC 15444-2, those that it writes now, and what it
  refuses beside them.
- [General encoding](general-encode.md) records the design, public API, limits
  and staging of the construct-based encoder.
- [Writing JP2 and JPH files](file-writing.md) describes the boxes written round
  a codestream, the colour, ICC profiles, palettes, channels and metadata
  admitted, and what is refused.
- [Motion JPEG 2000](motion-jpeg-2000.md) describes how the pictures of MJ2
  files are decoded and their times found, and how such files are written. It
  lists every box that is read or written, the readings chosen between two
  editions of the text, and what is refused.
- [JPX files](jpx.md) lists every box that the reader of JPX files uses, how a
  caller takes one codestream to decode, renders one compositing layer or plays
  the pictures that the layers make together, how such files are written, the
  rules that a file may break and still be described, and what is refused.
- [Colour code points](colour-code-points.md) lists every value of Rec. ITU-T H.273
  that a JPX or JPH file can give its colour by, whether it is rendered, and how
  it becomes sRGB.
- [JPIP](jpip.md) describes how regions of an image are served and fetched
  over a network, which package owns which part, what exists so far, every
  request field that is used, ignored or refused, how a client makes a codestream
  or a file of what it has received, the server and the client over HTTP and how to
  use them safely, the limits, and the readings chosen.
- [Native planes](native-planes.md), [JP2 mapped presentation](jp2-presentation.md)
  and [Part 1 precision](part1-precision.md) explain sample and presentation
  behaviour.
- [Scalable lossless encoding](scalable-lossless.md),
  [eight-component coding](native-eight-components.md),
  [rate control](encoder-rate-control-calibration.md) and
  [lossy HTJ2K](ht-lossy-public-api.md) contain encoder limits and evidence.
- [C ABI safety contract](c-abi-safety-contract.md) covers the experimental
  native interface, for decoding, encoding, and reading and writing JPX and Motion
  JPEG 2000 files.
- [Python binding](python-binding.md) covers the experimental
  inspection, decode to numpy arrays from memory or as needed from a path or
  file object, metadata reading, colour conversion with ICC profiles, the
  layers and pictures of JPX files, encode from arrays, reading and writing
  Motion JPEG 2000 files, a JPIP client and server, and its typed exceptions.
- [JPX, Motion JPEG 2000 and Part 2 in the adapters](adapters.md) names each
  operation of the facade on such files in C, Python, the command line and
  WebAssembly, says which are built, and what each adapter leaves out and why.
- [WebAssembly package](wasm.md) covers the experimental package that inspects,
  decodes and encodes in a browser, a worker or Node: its options, typed arrays,
  canvas pixels, errors, memory and limits, and an example page.

## Integrate or contribute

- [Testing](testing.md) distinguishes the self-contained gate from opt-in
  corpus qualification and records selected evidence.
- [Architecture](architecture.md) describes crate ownership and codec mechanisms.
- Historical records keep the evidence of removed modules:
  [indexed tiled HT exploration](ht-indexed-foundation.md),
  [tiled HT depth calibration](ht-indexed-persistence.md),
  [lossy HT spatial-region calibration](lossy-ht-spatial-region-calibration.md)
  and the superseded [HTMIX disposition](htmix-disposition.md).
- [Contributing](../CONTRIBUTING.md) provides setup, verification and
  documentation guidance; [release preparation](releasing.md) is separate from
  everyday development.

Qualification results in these documents apply to their stated inputs and
revisions. They do not imply support for every JPEG 2000 or HTJ2K profile.
