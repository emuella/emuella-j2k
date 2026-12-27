# Application choices and compatibility

Run the [in-memory round trip](getting-started.md) or start with
`emuella-j2k info --json image.jp2`. Choose the
[profile](supported-profiles.md) for both the input and the result you need.
Inspection reads structure. Discovery checks a particular request. Neither
proves that the packets, palette indices or later source reads will succeed.

## Choose a Rust operation

Use `emuella-j2k` with its default `std` feature. The [Rust map](rust-api.md)
covers options, features and alternatives. [Verification](testing.md#application-compatibility)
runs the linked examples.

| Task | Start here | Example |
|---|---|---|
| Inspect, then decode a whole image | `inspect` classifies support by default. `decode` defaults to owned, rendered planes. Choose `DecodeMode::Components` for native samples. | [Compare channel and source indices](../crates/emuella-j2k/src/lib.rs) |
| Read a window | Use `decode_partial` for native components or `decode_rendered_partial` for display. Choose an image-relative full-resolution region or a tile. Set reduction or leading quality layers as needed. | [Off-grid sYCC crop](../crates/emuella-j2k-test-support/tests/rendered_description.rs) |
| Supply storage | Use `decode_shape` for a full image or `decode_partial_info` for a native window. Check each plane, use checked byte strides and call the matching `*_into` function. | [Padded rows](caller-owned-output.md) |
| Change windows on an immutable source | Open `SourceDecoder` once for raw native reads or `SourceFileDecoder` for JP2/JPH components or presentation. The latter returns owned images only. | [Repeated windows](../crates/emuella-j2k/src/lib.rs) and [indexed execution](../crates/emuella-j2k-test-support/tests/part1_source_index.rs) |
| Encode a bounded profile | `encode` defaults to lossless JP2. For HT choose `encode_htj2k` or `encode_htj2k_lossy`, with the `_jph` forms for files. [Rate and transform constraints](rust-api.md#encoding-choices) differ. | [Lossless JP2](getting-started.md) |
| Control coding parameters | `encode_general` writes a reversible raw stream by default. Use `encode_general_with` for layers, budgets and cancellation, `encode_general_file` for JP2/JPH, or `wrap_codestream` for existing bytes. | [Limits, layers and cancellation](../crates/emuella-j2k-test-support/tests/general_encode_facade.rs) |
| Handle a refusal | Match structured errors. Correct invalid options or short storage. For unsupported features choose another admitted request. Treat damaged data, exhausted budgets, source failures and cancellation separately. | [Match error variants](error-handling.md#invalid-input-and-unsupported-requests) |

For native windows the default is the image component domain. Check the
[component-zero exceptions](rust-api.md#partial-requests) before switching
to positioned reads. Explicit indices select source components in request
order. Their dimensions, sign, precision and sampling may differ.
For presentation, replace sizing from the first channel alone with
`decode_rendered_description` or `decode_rendered_partial_description`.
On a file decoder use `rendered_description` or `rendered_partial_description`.
Read [every channel](jp2-presentation.md#discovering-rendered-channels) in
output order, with no source index. The colour model distinguishes straight
from premultiplied opacity, last in RGBA. Mixed formats need owned planes.
Use the same options for discovery and decoding.

Lower [decode limits](rust-api.md#caller-decode-limits) for small devices.
Use the `*_with_stop` calls where offered. A stop request is cooperative and
cannot interrupt a blocked source callback. For separate preparation,
retained scratch, work counters or an optional HT result, compare the
[specialised calls](rust-api.md#choosing-a-decoder) before switching.
None is deprecated.

For the general encoder, check `general_encode_requirements` before allocating
samples. Separately compare `bytes` with `maximum` from
`general_encode_decoder_packet_state`. An excess identifies a tile this decoder
refuses even if encoding succeeds. A fit checks only this build's
[packet-state limit](general-encode.md#limits-and-storage).

## Choose the image explicitly

- Ordinary JP2/JPH access to a compatible JPX file with several contiguous
  codestreams gives native components of the first. Compare
  `ContainerInfo.brand_bytes` and `compatible_brand_bytes` for exact four-byte
  values. For [JPX](adapters.md#reading-jpx-files), call `read_jpx`, check
  departures, then use `read_jpx_codestream` or `decode_jpx_layer` with
  a zero-based index. For frames iterate `compose_jpx` or select a
  presentation thread with `compose_jpx_thread`. Bound boxes and frames.
  JPX calls take no stop flag. See the [CLI examples](../crates/emuella-j2k-cli/tests/jpx.rs).
- For [Motion JPEG 2000](adapters.md#motion-jpeg-2000), use `Mj2Movie::read`,
  select a track by ID, then call `sample` or `frame` with a zero-based index. Use
  `sample_at(time, timescale)` for movie time including edits. A time can
  have no sample. Audio is returned as bytes. See the
  [frame and time examples](../crates/emuella-j2k-cli/tests/movies.rs).
- For [JPIP over HTTP](jpip.md#the-client), use the `std` package
  `emuella-jpip-http`. Its blocking client defaults to JPP on plain HTTP.
  After `fetch(&Query::default())`, check `image_size()` even on
  [completion](../crates/emuella-jpip-http/tests/hostile_server.rs). It can
  be `None`. With known dimensions set `fsiz`, `roff` and `rsiz`. Bound time
  and cache. A complete response can still leave `picture()` waiting for
  bins. Use `stop_with` for cancellation. See a
  [regional fetch](../crates/emuella-jpip-http/tests/client.rs).
- With your own transport, use `emuella-jpip` for
  [queries and windows](../crates/emuella-jpip/src/lib.rs), replies, sessions
  and cache. It needs only `alloc` without default features. The codec facade
  [plans and rebuilds bins](jpip.md#the-data-bins). Keep the
  [older interface](jpip.md#the-older-interface) of `Request`, `ResponseFields`
  and `deliver` for its stateless JPP subset.

[Independent comparisons](interop-probes.md) cover selected Part 2,
static JPX and JPP cases. Disputed transforms, animation, presentation
threads, JPT and changed-target handling remain unverified independently.
The colour measurements establish no general error bound.

## Use an adapter

- **[C](../crates/emuella-j2k-capi/README.md)** uses synchronous calls and
  opaque Rust-owned results. Destroy each handle once. Keep positioned
  callbacks and immutable bytes alive for the decoder. Set `struct_size`,
  `abi_version` and zero reserved fields. Select the general decoder for
  raw input, a container decoder for JP2/JPH or the indexed regional decoder
  to reuse classic Part 1 headers with explicit workspaces. Use
  `emuella_j2k_general_decode_with_work` to request [execution counters](../crates/emuella-j2k-capi/tests/native/general.h).
  Missing observations stay absent. For [container requests](../crates/emuella-j2k-capi/tests/native/container.h),
  use `emuella_j2k_container_decoder_file_type` for the brand and
  `emuella_j2k_container_decoder_describe_rendered` with rendered mode for
  channels. Read `emuella_j2k_inspection_color_model` and the descriptors.
  The original description call still refuses rendered requests.
  Check [statuses](c-abi-safety-contract.md#errors-and-diagnostics) and use
  cancellable variants where available. There is no C JPIP binding.
- **[Python](python-binding.md)** copies bytes into `Decoder` and defaults
  to components. For display use `describe_rendered(**request)` then
  `decode(mode="rendered", **request)`. The same pair works on
  `SourceFileDecoder`. Omit `mode` and `cancel` from the description.
  Keep `describe` for components. Planes are owned
  NumPy arrays. Positioned decodes accept `CancelFlag`. In-memory `Decoder`
  calls run to completion. Catch [typed exceptions](python-binding.md#exceptions)
  and check `UnsupportedError.feature`. Use `Encoder` for arrays and
  `JpipClient` for network windows.
- **[CLI](command-line.md)** renders by default. Select `--components` for
  native output. Read [JSON on stdout](../crates/emuella-j2k-cli/tests/reading.rs)
  with `info --json` and allow extra members. Errors go to stderr with exit 2.
  Check [replacement and interruption rules](command-line.md#files-that-are-written)
  before using `--force`. A set of renames can succeed only in part.
  Use `encode` to write a file and `serve` or `fetch` for JPIP.
- **[WebAssembly](wasm.md)** copies bytes into `Decoder`. It defaults to
  component planes. Use `decodeRgba()` for 8-bit canvas pixels. A rendered
  shape omits individual channel formats. Read them on the decoded image.
  Use `encode` for raw bytes. Release the decoder with `free()`.
  [Results survive disposal](../crates/emuella-j2k-wasm/tests/declarations.mjs).
  Check [error names and attributes](wasm.md#errors). Calls are synchronous.
  Use a worker for interruption. There is no positioned I/O or JPIP.

## What survives failure

Follow the [caller-output table](caller-owned-output.md#validation-failures-and-reuse).
Prepared execution, raw source writes, general Part 1 component writes,
mapped JP2 presentation and rendered partial writes leave failed targets
unchanged. Other profiles have their own contracts. In C, component copy
bounds errors preserve destination bytes and failed general reads leave the
optional work report untouched. C callers copy from a library-owned image.
[Writer callbacks](c-abi-safety-contract.md#writer-callbacks) can have
delivered bytes before reporting failure.

`encode_general_into`, `encode_general_file_into` and `wrap_codestream_into`
preserve the vector contents on error. `write_jpx_into` checks the complete
file and destination size before copying. `encode_into` has no general
unchanged-vector guarantee. Prefer owned output when publishing only after
success.

## Reviewing changes

### Current pre-release policy

Version `0.1.0` is in source. The packages are unpublished. Pin the revision
you test and use matching generated artefacts. Preserve working callers by
default, including the Rust 1.97.1 floor. The experimental adapters and C ABI
major zero carry no release stability guarantee.

An addition must preserve existing calls. A behavioural change affects an
observable result even if the signature stays the same. Treat incompatible
behaviour as a break. Review these examples alongside each interface's guide.

| Interface | Compatible candidate | Behaviour to check | Breaking example |
|---|---|---|---|
| Rust facade | A new query or field on a non-exhaustive result | Admission, domains, limits, defaults, errors and encoded bytes | Lost re-export, trait implementation or feature, new required trait item, changed fixed type or higher Rust floor |
| JPIP protocol | A separate framing helper | Window rounding, wire bytes, cache identity and refusals | Narrower accepted query, changed legacy request meaning or loss of `no_std` |
| JPIP HTTP | Optional client setting with existing default | Completion, retries, traffic counts, timeouts and cancellation | Requiring dimensions on every completed discovery or changing a public error's meaning |
| C ABI | New symbol or distinct descriptor | Status codes, output on failure and callback use | Changed layout, ownership, calling convention, threading or reserved-field meaning |
| Python | New method or optional keyword | Defaults, array shape, dtype and exception attributes | Removed import, renamed keyword, changed ownership or higher [Python and NumPy requirements](python-binding.md#versions-of-python) |
| CLI | New option or extra JSON member | Exit codes, stream separation and file replacement | Repurposed flag, changed JSON type or silent overwrite |
| JavaScript and TypeScript | Optional property or new export in both | Typed arrays, disposal, errors and omitted arguments | Newly required option, narrower input or shorter result lifetime |

Review the [generated Rust diff](../CONTRIBUTING.md#facade-public-api-snapshot),
feature builds and [adapter checks](testing.md#canonical-local-gate).
Compare affected old and new consumers, including refusals. For native
changes test the old header against the new library as well as current
C11 and C++17 callers. Document intentional differences in the relevant
guide and pull request. The application contract excludes implementation
crates, diagnostic commands, generated glue internals and exact message wording.

A deprecation keeps the old use working. Name the replacement and show tested
before-and-after calls, including any remaining difference. Announce it in the
guide and release notes. Check warning-as-error builds before adding Rust or C
attributes, Python warnings, CLI notices or JavaScript and TypeScript warnings.
A new warning can itself break a consumer. Seek explicit approval for a break.

### Proposed first-release policy

Use **0.1.0** for the first release, subject to maintainer approval.
No published baseline was found for these packages. Check registry names,
versions, tags and releases again before publication. A source checkout
reporting `0.1.0` can predate these interfaces. Compare revisions and follow
the [migration notes](release-notes-0.1.0.md#moving-from-a-source-checkout).
Keep the dry run unpublished. If a public pre-release is wanted, choose
its version separately, align manifests, dependency requirements and
package metadata, and qualify that build before seeking approval.

For the **0.1.x** series, preserve the following application contracts.

- The `emuella-j2k` Rust facade, including its specialised calls and
  [feature boundaries](rust-api.md#features-layers-and-local-api-reference).
  Keep Rust 1.97.1 as the minimum. The development pin is 1.99.0.
- The `emuella-jpip` protocol, including the older stateless JPP interface
  and the `alloc` build without default features. Include the documented
  `std` client and server in `emuella-jpip-http` if the maintainer accepts
  [the HTTP proposal](#jpip-http-decision).
- The documented CLI commands, options, JSON types, exit codes and file
  handling. A consumer must allow additional JSON members.

Use patch releases for compatible fixes, additions and deprecations within
0.1.x. A removal, incompatible behaviour or higher Rust floor requires a
new minor series, at least 0.2.0. From 1.0, use patch releases for compatible
fixes, minor releases for compatible additions and deprecations, and major
releases for breaks. Include migration notes and example results with each
change. No support period or release date has been set.

Keep the C and Python adapters experimental and the WebAssembly bundle
private and experimental. Continue the caller checks above for all three.
Pin exact builds and keep each header or generated module with its matching
binary. Package 0.1.0 retains **C ABI major zero**, with no binary stability
guarantee. The [major-one gates](c-abi-safety-contract.md#remaining-requirements-for-major-one)
include platform export controls and shared-library versioning and need a
separate decision. A Python `abi3` tag concerns the CPython runtime only.

### Cargo dependency order

For a registry release, take only the approved packages and their required
dependencies. Make each group available before moving to the next.
The order below covers the workspace dependencies at 0.1.0.

1. `emuella-j2k-accel`, `emuella-j2k-container`, `emuella-j2k-icc`,
   `emuella-j2k-tier1` and the independent `emuella-jpip`.
2. `emuella-j2k-ht` and `emuella-j2k-transform`.
3. `emuella-j2k-codestream`.
4. `emuella-j2k-core`.
5. `emuella-j2k`.
6. `emuella-jpip-http` after both the facade and protocol. The optional
   registry packages `emuella-j2k-capi` and `emuella-j2k-wasm` can follow
   the facade independently of HTTP. Keep the generated JavaScript
   package private regardless of Cargo eligibility.
7. `emuella-j2k-cli` and `emuella-j2k-python` after HTTP.

The eight lower-level codec crates in steps 1–4 are implementation
dependencies. Pin them exactly for lower-level work and keep every
published dependency range usable by its consumers. Check the normalised
manifests as well as the workspace lockfile. Leave `emuella-j2k-test-support`
unpublished. Test fixtures, fault injection, fuzz targets and diagnostic
interfaces remain development tools.

### JPIP HTTP decision

Both the CLI and Python crates require `emuella-jpip-http` unconditionally.
Its Cargo eligibility lets the workspace package them. The maintainer
must still choose how to treat the HTTP crate before publishing.

| Choice | Consequence |
|---|---|
| **Recommended** — support the Rust HTTP API | Publish it after its dependencies. Applications already have [client and server guidance](jpip.md). Review changes to both for 0.1.x compatibility, including limits, completion, cancellation and errors. |
| Publish as an implementation dependency only | Both dependent Cargo packages can still follow. The source and public items are visible to everyone. Revise the application guidance before publication and keep dependent builds working across permitted versions. Users wanting a supported Rust API would supply their own transport over `emuella-jpip`. |
| Defer the HTTP crate | Defer registry publication of **both** dependent crates. The Rust facade, protocol and C adapter do not need it. |

The CLI archive and Python wheel already contain the HTTP implementation.
The Python source distribution includes the local crates for rebuilding.
These routes can be considered separately without publishing the Rust
adapter crates or HTTP on a registry. Each still needs its own
[qualification and approval](releasing.md).
