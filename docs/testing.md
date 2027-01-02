# Testing and corpus boundary

Ordinary tests are Layer 1: small, deterministic, project-authored inputs
created in memory. They require no network, external executable, or adjacent
repository. `emuella-j2k-test-support` contains the shared generator and
round-trip tests.

## Canonical local gate

After committing the candidate, run `sh scripts/check.sh` from a clean primary
or linked checkout. The [contributor instructions](../CONTRIBUTING.md#canonical-verification)
describe its exact-commit/tree export, dirty-source refusal and disposable
build-output contract. The source audit remains a staging-tree audit; local
verification does not set a hosted-CI flag to bypass Git metadata.

The [documentation route](documentation-verification.md) adds a fixed group to
full verification and permits an inspected prose-only change with an explicit
comparison base. `sh scripts/check-docs.sh` is focused authoring feedback and
accepts dirty Rust documentation edits without a delivery claim.

The gate runs the existing policy and runner tests, source and dependency
notice audits, formatting, workspace and fuzz checks, workspace tests, strict
clippy, dependency policy and no-default-features checks. It also runs the
committed-tree wrapper's synthetic-Git behavioural tests, the mandatory lossy
HT public qualification and this focused parallel regression command. Hosted
CI runs both focused gates as well:

```sh
sh scripts/check-lossy-ht-public-matrix.sh
python3 scripts/run-nextest.py native-parallel -p emuella-j2k-test-support --features emuella-j2k-core/parallel --test native_planes --test jp2_presentation --test general_presentation --test native_eight_components --test default_thread_budget --test general_encode_facade
```

The lossy HT entry point discovers the exact smoke and complete test names and
checks that only the complete test is ignored before running that complete
264-cell matrix with the optimised Cargo profile. A rename, duplicate or
classification mismatch therefore fails instead of silently selecting zero
tests. The `workspace` Nextest configuration runs the six-cell unoptimised smoke
through one
257 × 193 U8 greyscale row, both input layouts and all three selected rates.
The complete matrix runs once, separately, through the checked entry point.

At source revision `cc9fabe2cea81007cb75dfb303b63b50396fd9fa`, the five former
unoptimised matrix tests took 435 seconds on the measurement host: 89 seconds
for main including a roughly 9-second cold compile, 39 seconds for boundary,
less than one second for extreme, 307 seconds for resource and less than one
second for minimum. The same five focused tests took 73 seconds in the
optimised profile including a 20-second cold compile; their test bodies took
7.08, 2.90, 0.04, 42.07 and approximately 0 seconds respectively. The
resulting `cargo test --workspace` took 43 seconds on the same host with
warm dependencies and a 9.88-second incremental workspace compile; the core
test binary took 6.85 seconds, including 2.79 seconds for the focused smoke.
The checked optimised entry point took 52.96 seconds for the complete matrix
after a 2.54-second incremental compile. These are local elapsed-time
measurements rather than hosted-run guarantees: toolchain, CPU, thermal state
and warm Cargo caches affect both compile and execution time. To time or
exercise only the ordinary smoke while editing, use:

```sh
python3 scripts/run-nextest.py workspace -p emuella-j2k-core --lib \
  -E 'test(=ht_lossy_public_tests::lossy_ht_public_smoke)' --success-output immediate
```

The workspace's ordinary tests exercise the scalar configuration; compiling
the codestream parallel feature alone does not exercise these full-image
caller-buffer and mapped-presentation paths. The focused command supplements,
rather than replaces, those existing gates. It can also run while editing,
without producing an exact-committed-tree verification claim.

The gate also runs `sh scripts/check-python-binding.sh`, which builds the
Python extension and checks its inspection, descriptions, refusals and arrays
against the facade's answers for the project-authored general-path and
container fixtures, from memory and from paths and file objects, and its
encodes against the facade's bytes. It runs the binding's JPIP client and server
against those of the command-line program, which it builds too. The interpreter
that runs them, `python3` or the one that `PYTHON` names, must have numpy 1.21.2 or
later. The check fails before it builds anything if numpy cannot be imported there. Hosted CI
makes a virtual environment of Python 3.13 for these tests alone and installs
there the version and hashes in
`crates/emuella-j2k-python/tests/requirements.txt`, the oldest numpy that has wheels
for that Python. See the [Python binding](python-binding.md#tests) for the test
design, and [below](#versions-of-python) for the other versions of Python.

The gate also runs `sh scripts/check-wasm.sh`, which builds the
[WebAssembly package](wasm.md#tests) and compares it with the native facade in
Node. The test checks selected generated signatures even without a TypeScript
compiler. Where neither `tsc` nor Deno is available, the test prints
`NOT CHECKED` for compilation and reports that part as `SKIP`. Run
the script with one of them installed after a change to the declarations or the
example.

### Application compatibility

The [application guide](application-api.md) links the examples and tests
for each task. The full gate checks the
[facade snapshot](../CONTRIBUTING.md#facade-public-api-snapshot). It tests
the separate JPIP packages through public calls, including a window with a
non-zero image origin and a completed HTTP discovery without dimensions.
The no-default-features group includes `emuella-jpip`. The HTTP client
and server require `std`. The CLI tests run the program and compare
`info --json` with expected output, including a file named `--json`.

### Testing without default features

The full gate checks the libraries without default features, then compiles
these host test targets separately so Cargo cannot combine their features.

```sh
cargo check -p emuella-j2k-core --tests --no-default-features
cargo check -p emuella-j2k --tests --no-default-features
```

The host harness uses `std` for fixtures. The library keeps its
[`no_std` compilation contract](rust-api.md#features-layers-and-local-api-reference).
Tests of specialised HTJ2K routes, workspace calls and resource-bounded
encoders that require the `std` feature run in the default configuration.
The two commands check compilation only.

## C and Python safety checks

Run these separately from the canonical gate on Linux GNU x86-64.

```sh
sh scripts/check-c-api-miri.sh
sh scripts/check-c-api-sanitised.sh address
sh scripts/check-c-api-sanitised.sh thread
sh scripts/check-python-decode-sanitised.sh
```

Use nightly Rust with `miri` and `rust-src`, Clang with its sanitiser
runtimes and `nm`. Miri runs the [pointer and handle tests](c-abi-safety-contract.md#pointer-handle-and-callback-checks)
with Rust callbacks. The positioned callback uses exposed provenance, which
limits what Miri can check. The C sanitiser runs also exercise the C11 and
C++17 consumers.

The Python check uses `python3` or the interpreter named by `PYTHON`, with
NumPy installed. It checks the imported extension's path and AddressSanitizer
symbols, runs the [general decoder tests](python-binding.md#tests) and
positioned decoder comparisons, then mutates authored inputs and requests
with seed 200. Every decoder must both decode and refuse cases. Successful
decodes must match their descriptions, array shapes, types and output limits.
The Rust extension is instrumented. The interpreter and NumPy use their
ordinary builds and leak checking is disabled for this process.

## Versions of Python

The binding supports [CPython 3.10 to 3.14](python-binding.md#versions-of-python)
with one build, and every pull request runs all its tests on each:

| Job of hosted CI | Versions of Python |
|---|---|
| `test`, in the canonical gate on Linux | 3.13 |
| `binding-versions`, on Linux, which waits for nothing | 3.10, 3.11, 3.12 and 3.14 |
| `windows-adapters` | 3.13 and 3.10 |

The [release dry run](releasing.md#binary-packages) installs and tests the wheel on
all five, on Linux and Windows. For each Python, the tests use the [oldest numpy that
has wheels](python-binding.md#numpy) for it: on 3.10 to 3.12 a numpy 1, which on 3.10
and Linux is the oldest that the package admits, and on 3.13 and 3.14 a numpy 2.

To do the same, name interpreters that have numpy:

```sh
sh scripts/check-python-binding.sh /path/to/python3.10 /path/to/python3.14
```

The scripts themselves need Python 3.11 or later, except for this one.

## Native kernels and single-tile encoding

The hosted `platform` jobs use Linux x86-64 and aarch64. The same gate runs
in `windows-tests` on x86-64. Use Python 3.11 or later and the pinned Rust
toolchain. Choose the command for the native host.

```sh
python3 scripts/check-platform.py x86_64
python3 scripts/check-platform.py aarch64
```

The [runner](../scripts/check-platform.py) requires AVX2 and BMI2 on x86-64
and NEON on aarch64. It starts a fresh process for each forced HT backend
because the decoder caches the selection. The automatic HT choice stays
scalar. A missing backend, a changed exact test name, zero passes, or missing
execution evidence fails qualification. The canonical local gate runs the
[negative controls](../scripts/test-platform.py). Run the native gate separately
to qualify the machine.

### Kernel inventory

The [acceleration crate](../crates/emuella-j2k-accel/src/lib.rs) selects the
following implementations with `simd`. The HT crate's `std` feature also
enables that feature on the acceleration crate. Every row has a portable
implementation.

| Operation | aarch64 | x86-64 |
|---|---|---|
| Even low-first inverse 5/3 on one line | `inverse_reversible_5_3_even_first_low_neon`, four lanes | AVX2, eight lanes |
| Split even and odd low-first inverse 5/3, vertical even synthesis into u8 or row-major i32 | Portable | Separate AVX2 kernels |
| Transpose i32 or f32 stripes | `transpose_32bit_neon`, 4 × 4 | AVX2, 8 × 8 |
| Serial low-first inverse 9/7 on complete f32 row pairs | Portable | AVX-512F, 16 lanes |
| Transpose and pack i32 to unsigned u8 | Portable | AVX2 with an 8 × 8 helper |
| HT reconstruction through the octet dispatch | `reconstruct_neon` via its checked dispatch | AVX2 for both x86-64 choices |
| Cleanup-only HT reconstruction on full 64-column row pairs | Portable | Automatic selection with AVX-512F, BW, CD, VPOPCNTDQ and VBMI2, 16 samples |
| Prepared HT octets | Scalar extraction and NEON reconstruction for both densities | Ordinary AVX2 uses scalar extraction. Dense AVX2 uses the octet gather. AVX2 with BMI2 uses PEXT for both densities. |
| Prepared HT codeword octets | Unpack the words and use the same NEON path | Ordinary octets use the corresponding unpacked path. Both dense choices use the codeword gather. |

The two gathers live in the [isolated module](../crates/emuella-j2k-accel/THIRD_PARTY.md).
The [direct tests](../crates/emuella-j2k-accel/src/platform.rs) exercise the
even combined line, both stripe types and every HT row. They compare every
NEON routine and the corresponding x86-64 paths with portable results.
They do not claim direct coverage of the additional x86-only synthesis and
packing kernels. Test-only observations come from the vector loops, HT
kernels and returns from the two gather calls. The tests require the expected
observations per call, including no vector work on rejected input.

The [cleanup row tests](../crates/emuella-j2k-accel/src/ht_rows/tests.rs)
compare individual bit reads with the kernel at field widths 1 to 31
and all eight starting alignments. They check predictor updates, the
last fill bit, invalid descriptors and overflow. The HT block tests
compare both coefficient forms and the peak with the general pass
at every supported depth. On a host with the required extensions run
`cargo test --locked --release -p emuella-j2k-accel --all-features ht_rows -- --nocapture`
with `EMUELLA_J2K_HT_BACKEND=auto` and check for `selected true`.
An explicit choice of backend bypasses this kernel. The cleanup
dispatch and row selection share the process's first override value.

The separate [inverse synthesis tests](../crates/emuella-j2k-transform/tests/line_synthesis.rs)
compare the serial plane with individual lines, including output bits,
the first non-finite result, boundary dimensions and padded strides.
Run `cargo test --locked --release -p emuella-j2k-transform --features simd --test line_synthesis`
on a host with AVX-512F for the accelerated cases. Other hosts exercise
the portable path. The x86-64 platform gate still requires AVX2 and BMI2.

The HT tests use `ht_cleanup_dispatch_for_backend` and compare coefficients,
predictors, consumed bits and typed errors for ordinary, dense and packed
variants. They cover all sign masks, bit lengths including 0 and 16,
sparse and dense lanes, unaligned starts, exact and short sentinels, wrapping
offsets and invalid flags. The line and stripe tests cover extrema, vector
boundaries, tails, offsets and padding.

### Stream and resource controls

The [authored inputs](../crates/emuella-j2k-test-support/tests/platform.rs)
use a 521 × 277 tile at (3, 5) and two wavelet levels. One-thread stream
digests come from the uninstrumented encoder at
`6f90a8c424d08e22bb90068aa34635cfbfd720e2` with Rust 1.99.0 and the locked
dependencies. For each case the test compares the complete two-thread
codestream with that one-thread control after working and output storage
refusals, reusing the same caller vector with its prefix intact.

The runner sets `--cfg emuella_platform_test` for these optimised tests only.
The successful parallel encode must join one worker beside the caller in both
wavelet passes per component at the first level. The one-thread control must
never share a level. The smaller second level stays below two production
grains. The separate bounded lossless and indexed tests check storage and
thread limits, allowed source reads and recovery after I/O failure.

Classic RGB 5/3, HT greyscale 5/3 with byte layers and fine-step classic
greyscale 9/7 reconstruct exactly. The retained 9/7 quality layers pin a peak
error of 7 and a sum of squared errors of 296,981 for this input. In the HT
decode the audit compares all 69 sets with the project-authored pass and
requires native acceptance. The runner also checks the kernel observations
during that decode. The live AVX2 reader extracts directly before vector
reconstruction. AVX2 with BMI2 and NEON use prepared codewords here.
These checks make no throughput claim.

For a Linux aarch64 functional check under emulation, install the Rust
target, a suitable cross-linker, target libraries and emulator. For example,
with a matching sysroot, run

```sh
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER='qemu-aarch64 -L /usr/aarch64-linux-gnu' \
python3 scripts/check-platform.py aarch64 --emulated
```

The runner labels this result as emulated. Cross-compilation alone gives
build evidence only.

## Windows

Every pull request must pass on Windows too. So C consumers use standard C alone
and compile without warnings in Visual Studio, what needs Unix is under
`cfg(unix)` or a skip that says so, and Python opens text with an `encoding`.

Hosted CI builds and tests on Windows x86-64 with Visual Studio's tools, in
two jobs beside the Linux ones that wait for nothing:

| Job | Runs |
|---|---|
| `windows-tests` | `workspace` (including the command line), the native platform gate and the documentation tests |
| `windows-adapters` | The C library with its native consumers, the Python binding on two versions of Python, and Clippy over what is compiled for Windows |

They repeat what can depend on the system. The Linux job alone runs the canonical
gate, with its audits, the policy of dependencies, the public API snapshot, the
fuzz workspace, WebAssembly and the full set of feature and optimised checks.
A change that takes the [documentation route](documentation-verification.md)
there still runs both Windows jobs, `platform` and `binding-versions`.

To run the same on Windows, with Python 3.11 or later:

```sh
python scripts/run-nextest.py workspace --workspace
python scripts/check-platform.py x86_64
python scripts/check-c-api-windows.py
sh scripts/check-python-binding.sh
```

The last is for the shell that comes with Git, and takes the interpreter from
`PYTHON`. The [C library's README](../crates/emuella-j2k-capi/README.md) says how to
link on Windows. The canonical gate itself needs the file modes of a Unix system.
Every text file is checked out with the line endings that it has in the
repository, on every system.

## Nextest configurations and reports

Ordinary Rust tests use `cargo-nextest` 0.9.146 or later, with 0.9.146 pinned in
hosted CI. `scripts/run-nextest.py` checks the installed version before the
build and uses `.config/nextest.toml`. Slow tests emit a warning every five
seconds; that warning does not terminate them. Tests have zero retries and
named configurations inherit the CI profile's `fail-fast = false` policy.
Cargo continues to run doctests separately, including the same feature/filter
selections wherever the previous command included doctests. C API consumers,
fuzz, documentation, source, dependency and package checks keep their own gates.

`scripts/check-full-runtime.sh` retains these separate invocations:

| Configuration | Cargo build and test selection |
|---|---|
| `workspace` | Default scalar workspace unit/integration tests |
| `core-all-features` | Core library with `--all-features` (`parallel` and `simd`), so that its work comparisons also run with parallel decoding |
| `lossy-ht-matrix` | Core library, release, exact ignored complete matrix only |
| `native-parallel` | Test-support with `emuella-j2k-core/parallel`; `native_planes`, `jp2_presentation`, `general_presentation`, `native_eight_components`, `default_thread_budget`, `general_encode_facade` |
| `lossless-parallel-release` | Test-support with `parallel`, release; `lossless_parallel`, `lossless_bypass` |
| `codestream-parallel` | Codestream with `parallel`; `scalable_lossless::parallel`, `parallel_decode_tests::parallel_decode_plan_requires_multiple_workers_for_dispatch`, `forced_full_synthesis_backends_are_exact_reusable_and_memory_bounded` |
| `codestream-forward53` | Codestream with `parallel`; `scalable_lossless::forward53_tests` |
| `transform-analysis53` | Transform with `parallel,classic-execution-diagnostics`; `analysis53` |
| `transform-window-parallel` | Transform with `parallel`; `window::parallel_degenerate_geometry_tests` |
| `forward53-panels` | Test-support with `parallel,classic-execution-diagnostics`, release; `forward53_panels` |
| `ordinary-dispatch` | Test-support with `classic-execution-diagnostics`, release; `forward53_panels`, `ordinary_dispatch` |
| `codestream-diagnostics` | Codestream with `parallel,classic-execution-diagnostics`; `scalable_lossless::diagnostics` |
| `example-lossless-parallel` | Test-support's `lossless_parallel` example tests |
| `example-bypass-batch` | Test-support's `lossless_bypass_batch` example tests |

The release dry run uses the same scalar workspace selector under the distinct
`release-workspace` report identity. Its existing package/distribution gates
remain separate.

Reports use `junit.xml` within each configuration's directory under
`EMUELLA_NEXTEST_REPORT_DIR`. The committed-tree wrapper defaults that root to
the original checkout's ignored `target/nextest`, outside the disposable export
and its cleanup child. Hosted CI uses a sibling `nextest-reports` root and
preserves it after cleanup. Nextest's store is explicitly configured:
`CARGO_TARGET_DIR` alone does not redirect it. When running from an unpacked
source tree, set an external report root as well as external Cargo build output.

Each report names its configuration and emits all skipped tests. A filtered
configuration can therefore repeat a skipped name from another report. Keep
configuration, package, binary, full test name and ignored status together when
comparing inventories; adding report totals does not measure unique coverage.
The matrix guard requires exactly one ordinary smoke and one ignored complete
test by their full names, then selects only the complete test in release mode.
The optional export test remains excluded. The smoke, the 264-cell complete
test, its 120 expected successes and all cross-rate/layout assertions are
unchanged.

## Optional corpus verification

Optional conformance and interoperability work is Layer 2. The first inspection
smoke runner consumes the pinned `layer2/conformance-jpeg-2000` suite and its
locally materialised `jpeg-2000/conformance` pack:

```sh
python3 scripts/run-layer2-conformance-inspection.py \
  --testdata /path/to/emuella-testdata
```

The explicit command is the opt-in boundary. It does not acquire data or
accept terms. Before invoking the codec, it requires the locked catalogue
commit and a clean tracked checkout, checks the suite revision and pack
version, verifies every inventory file and the authoritative archive digest,
and recomputes the complete materialised-tree digest. It then selects every
`.j2k`, `.htj2k`, `.jp2`, and `.jph` inventory candidate, requires exactly one
catalogue-owned format/cohort classification, and inspects each file in its own
process with a per-file timeout. Integrity failures, empty or unclassified
selections, crashes, timeouts, unexpected acceptance or rejection, and
rejection-diagnostic mismatches make the run fail.

All six Layer 2 runners build the CLI automatically before the first case.
They require a clean Git checkout, including the committed modes and bytes
and no non-ignored untracked files. They export the complete tree from Git
objects and build `emuella-j2k-cli`'s `emuella-j2k` binary in a fresh target
directory with `--locked`, the pinned toolchain, the host target, the dev
profile and default features. Compiler flags, profile overrides, wrappers and
custom build directories from the environment are ignored. Cargo configuration
files visible from the export or in Cargo home cause a refusal. Choose a
separate `CARGO_HOME` and `CARGO_TARGET_DIR` if necessary.

The runners share builds in `target/layer2` or `$CARGO_TARGET_DIR/layer2`.
A matching record binds the codec commit and tree, runner commit, Cargo and
rustc versions, build options and executable SHA-256. The runners check that
record and the executable on reuse. A damaged entry stops the run. Choose a
fresh target directory to rebuild. The ordinary `target/debug/emuella-j2k`
path is still accepted by `--codec` in bound mode, but its contents are never
used or overwritten. Every case runs through a private execution snapshot.
The runner reports the build and snapshot digest, then rechecks the snapshot,
cached binary and checkout after the run. Keep the checkouts idle and use a
trusted local toolchain, dependency store and private cache. The record cannot
authenticate a cache supplied by somebody else.

To measure a different revision with the same runner, pass
`--codec-source /path/to/clean/checkout`. Both checkouts must have the same
committed `testdata.lock.toml`. The runner reports their revisions separately
and builds the selected codec without modifying it. Only select trusted
source, as Cargo can execute build scripts.

Inspection, decoded-pixel and rendered-pixel runs also accept
`--unbound-codec --codec /path/to/executable` for diagnostic comparisons.
This bypasses the build, records the snapshot digest and labels the source
revision unbound. It cannot be combined with `--codec-source` or used for
qualification.

The deterministic summary separates J2K, HTJ2K, JP2, and JPH results by their
Annex C, Annex G, or informative Annex H cohort. Successful metadata inspection
does not mean native decoding is supported; those are distinct API outcomes.
Ordinary `cargo test` runs only project-authored runner and parser cases and
never invokes this live corpus journey.

Run structural inspection as the independent command shown above. It proves
only that the codec can parse and report the selected structures; it neither
decodes nor compares pixels and is not decoded-pixel qualification evidence.
The Annex H cohort holds codestreams that use Part 2 extensions: inspection
accepts them ([Part 2 signalling](part2-signalling.md)). Decoding admits the
[component transforms](part2-component-transforms.md), the
[point transforms](part2-point-transforms.md),
[variable DC offsets, variable scalar quantisation and precinct
lengths](part2-offsets-and-deadzones.md),
[trellis coded quantisation](part2-trellis-quantisation.md),
[arbitrary decomposition](part2-arbitrary-decomposition.md),
[symmetric kernels](part2-symmetric-kernels.md),
[precinct-dependent quantisation](part2-precinct-quantisation.md), the
[early bypass](part2-block-coder.md), and
[visual masking](part2-visual-masking.md).

### Annex H measurements

The suite's `extended_codestream_comparison` table binds the Annex H
codestreams to one PGX reference for each output component. Annex H is
informative and states no error bounds, so the runner measures and gives no
verdict:

```sh
python3 scripts/run-layer2-extended-codestreams.py \
  --testdata /path/to/emuella-testdata \
  --case annex-h/extended/mct1
```

Repeat `--case` for more cases, or leave it out for all of them. The runner
makes the checks of the inspection runner above, and refuses a table that sets
a limit or is not marked as measured only. The codec's `measure-pgx` command
then decodes a case once, with every component, and compares component `i` with
reference `i`, which must agree in size, precision and signedness; the runner
holds both to the values that the case declares. Annex H does not say which
reference belongs to which component, so the report repeats how the catalogue
ordered those of a case. It also
gives the peak absolute and the mean-squared error of each component. A case
that the codec refuses as unsupported is reported as `refused`; only a failed
decode or comparison fails the run. An error measured this way must not become
a limit: a limit needs a derivation of its own, fixed before any result is
consulted.

At codec revision `9264a61` (pull request #288) and catalogue revision `eb68396`
the runner measured every case as follows. No result is a pass.

| Case | Components | Reference order | Peak absolute error | Mean-squared error |
|---|---|---|---|---|
| `mct1` | 60 | Inferred from decoded samples, by component | 1 | 0.456 to 0.483 |
| `mct2` | 180 | Inferred from decoded samples, by group of three components | 1 | 0.409 to 0.484 |
| `mct3o` | 3 | File number | 1 | 0.066 to 0.158 |
| `nlt1` | 3 | File number | 2 | 0.456 to 0.527 |

Each figure is the range over the components of a case; the peak errors are the
same for all of them.

The catalogue orders the `mct1` and `mct2` references as a sort of their file
names that ignores punctuation does: 0, 10 to 19, 1, 20 to 29, 2, and so on, for
the components of `mct1` and for the groups of three components of `mct2`. Annex H
does not state this order. It was inferred from the samples that this decoder
gives for `mct1` and then tried on `mct2`. Those two cases therefore cannot show
that the components are in the right order. They show that each component is close to a reference of its own.
`mct3o` and `nlt1` had their file-number order before they were decoded.

`nlt1` exercises a gamma curve after the Part 1 component transform. The other
curves of [Part 2 point transforms](part2-point-transforms.md), the extensions
of [Part 2 offsets and deadzones](part2-offsets-and-deadzones.md),
[trellis coded quantisation](part2-trellis-quantisation.md),
[arbitrary decomposition](part2-arbitrary-decomposition.md),
[symmetric kernels](part2-symmetric-kernels.md),
[precinct-dependent quantisation](part2-precinct-quantisation.md), the
[early bypass](part2-block-coder.md), and
[visual masking](part2-visual-masking.md) have no case in Annex H.

### Annex H JPX files

The suite's `jpx_file_comparison` table binds the three JPX files of Annex H to
the TIFF references of their pictures. The rules above hold for them too: the
runner measures, and no result is a pass.

```sh
python3 scripts/run-layer2-jpx-files.py \
  --testdata /path/to/emuella-testdata \
  --case annex-h/jpx/multi-img
```

The codec's `measure-jpx` command, which is for this runner, reads a file once.
It lists [the rules that the file breaks](jpx.md#departures), renders every
compositing layer, and compares layer `i` with reference `i`. The runner holds
the pictures and the references to what the case declares.

- An integer picture is compared as `decode_jpx_layer` renders it.
- Rendering clips numbers to the nominal range, and the reference of the picture
  in half floats goes beyond it. That layer is rendered too, but what is compared
  is the samples of its codestream, widened from half floats without rounding or
  clipping.
- The references must be upright, with the high bit first. A fourth channel must
  be opaque everywhere, and is not compared. An ICC profile is reported and not
  applied.
- A picture without a reference is only rendered.
- A layer must have one colour specification, and the half floats must be its
  colours in order. Otherwise the case fails.
- The report counts the broken rules. It says `broken_rules=unknown` when the
  worker measured nothing and listed none.

Annex H does not say which picture a reference shows, and each reference records
how the catalogue settled it. When a file has several references of one shape,
each picture is compared with all of them. The report then says if its own is the
`nearest`. If it is not, the mapping is `contradicted`, and no reference is
exchanged.

At codec revision `5d584e4` (pull request #344) and catalogue revision `503d2d2`
the runner measured every case as follows, with one thread and with four. No
result is a pass.

| Case | Picture | Broken rules | Peak absolute error | Mean-squared error |
|---|---|---|---|---|
| `float` | The only one | `MinorVersion` | 0.00208 to 0.00415 | 3.70e-8 to 6.29e-8 |
| `multi-img` | 0 | `MinorVersion` | 1 | 0.067 to 0.118 |
| `multi-img` | 1 | The same | 1 | 0.076 to 0.127 |
| `reboxing` | 0 | Six: all but `ExtensionMetadataPlace` | 1 | 0.000039 to 0.000046 |
| `reboxing` | 1 | The same | No reference | No reference |

Each figure is the range over the three channels. Those of `float` are in the
units of its numbers, where 1 is the nominal white. The others are in steps of 8
bits.

The mapping of `multi-img` is supported. The mean-squared errors of either
picture against the other's reference are from 8946 to 11235. The mapping of
`reboxing` rests on the shape of the picture alone. Both references of
`multi-img` are upright with the high bit first, and embed the same ICC profile.
It describes sRGB: its colorants are within 0.0002 of those of sRGB, and its
curves within 0.00001. The profile therefore calls for no conversion.

Pinned qualification in CI is Layer 3. It should record the codec revision,
catalogue revision, pack ID and version, and pack digest. Restricted packs must
be pre-provisioned. Missing restricted data is never fetched as a side effect
of `cargo test`.

No Kakadu SDK, external codec binary or source, OpenJPEG/OpenJPH output,
standards insert, PDF, OCR transcript, or externally sourced fixture is
permitted in this repository. Another implementation may be executed as an
authorised black-box interoperability oracle, but only project-authored
summaries of observed behaviour may enter public project artefacts; its source,
binaries, fixtures, output payloads, verbatim diagnostics, generated files, and
other artefacts remain outside them. The only source-derived codec
exception is the closed set of OpenJPH-derived files and pinned inputs already
enumerated in `THIRD_PARTY.md`; changing that set requires prior maintainer
approval through an explicit human copyright, licence, provenance, and
architectural review.

Library support classification is structural and algorithmic. Exact-payload
classifiers, embedded reference-pixel replay, empty fixture-array placeholders,
and compatibility APIs named after an external codec do not belong in the
runtime crates. Corpus-specific expectations stay in `emuella-testdata` and its
harnesses.

### Reversible HTJ2K encode and JPH qualification

The public one-level qualification is algorithmic and self-contained. It uses
project-authored 257 × 193 odd-sized inputs for the eight greyscale/RGB ×
`U8`/`U16_LE` × planar/interleaved cells. Every cell is encoded twice and must
produce identical bytes. Structural parsing must identify an HTJ2K codestream,
the Part 15 SIZ and CAP signalling, HT-only COD block style, exactly one
decomposition level, the reversible 5/3 transform and no multiple-component
transform. Ordinary public component decode must reproduce each native plane
byte-for-byte. The U16 generator spans the complete unsigned native range.

Full-range U16 boundary qualification covers constant zero and maximum planes,
both checkerboard polarities, alternating rows and columns, and isolated
minimum or maximum samples at the first, middle and last positions. It runs at
1–4, 23, 53 and 63–65 pixels, across 64-sample code-block boundaries, cropped
63 × 65, 65 × 63 and 129 × 65 blocks, and odd 257 × 193 geometry. A codestream
test proves that the two 2 × 2 checkerboards transform to HH −131070 and 131070
and signal exponent 17. The scalar MagSgn fallback, empty-small-image
subbands, byte-aligned MEL termination and delayed VLC initial-nibble
consumption are therefore exercised by ordinary encode/decode rather than a
payload classifier. The exact low-level MEL regression is a 23 × 1 block with
coefficients `[1, 0 × 22]` at depth 2; the public regression is a 53 × 2 U8
image whose two rows contain values 0 through 52.

The same tests compare the public zero-level output with the pre-existing
codestream encoder for an algorithmic input, so dispatch widening cannot alter
that byte path. Negative cases cover decomposition counts above one, component
counts outside greyscale/RGB, signed or wrong-endian input, one-level stored
precision outside `U8`/`U16_LE`, and checked geometry overflow. These cases
must return structured errors rather than emit a partially supported stream.
Zero-level bytes are compared directly with the established encoder path, and
the canonical suite retains the existing U8, classic Part 1 and non-HT
behaviour checks.

The JPH writer repeats the complete greyscale/RGB × `U8`/`U16_LE` ×
planar/interleaved matrix at decomposition levels zero and one. Each cell is
written twice, parsed as one JPH container carrying one complete HTJ2K
codestream, and decoded through the ordinary public component route. The
extracted container payload must equal the corresponding `encode_htj2k`
output byte-for-byte. These deterministic Layer 1 checks establish container
structure, repeatability, exact native reconstruction and single ownership of
the codestream bytes; external decoder interoperability remains a separate
authorised black-box qualification.

The JPH admission tests also cover the Annex D boundary independently of
decoder success. Positive cases exercise the required signature, file type,
header and one-or-more codestream ordering; exact `jph ` brand, zero minor
version, required `jph ` compatibility membership, optional additional brands
and harmless duplicate membership; inherited uniform and varying `ihdr`/`bpcc`
forms; legal unknown box preservation; the JPH unknown-colour form without
`colr`; structurally
valid palette/mapping, channel-definition and resolution metadata; multiple
complete HTJ2K codestreams; and writer payload identity. Negative cases cover
missing, misplaced and duplicate structural boxes; conflicting file-type
fields; palette/mapping dependency and selector conflicts; malformed palette
tables and padding; channel-definition count, index, type, association, alpha
and unknown-colour contradictions; missing required colours, incomplete channel
lists and redundant default channel definitions; malformed, duplicate or
reversed resolution children;
absent codestreams; non-HT and incomplete primary or later codestreams;
trailing bytes after EOC; SIZ disagreement in dimensions, component count,
precision or signedness; reserved header fields; short, truncated, undersized
and overflowing box lengths; unsupported presentation versus structural-error
precedence; and caller-buffer atomicity.
A bounded deterministic mutation matrix rejects every strict prefix of a valid
JPH file and one-bit changes across signature magic and protected file-type
fields. Focused tests run through container parsing, inspection, shape
discovery, owned decode, incremental inspection and caller-owned decode.

These JPH tests do not claim JPH optional colour, palette, alpha or composition
support, multiple-codestream presentation, HTMIX presentation, general encoder or
decoder coverage, or external conformance. Structurally valid but unimplemented
presentation and decode profiles remain explicit support-classification
failures rather than container-invalidity results.

The standards and provenance basis is the bounded route recorded under
"Bounded reversible HTJ2K encode and JPH output" in `architecture.md`. All fixtures,
patterns and assertions are project-authored. The ordinary suite neither
invokes an external codec nor retains external payloads or diagnostics.
Private authorised black-box qualification under registered campaign scratch
passed the project-authored U8 PGM in both directions (2/2 aggregate) and the
full-range U16 PGM/PPM greyscale/RGB cases in both directions (4/4 aggregate)
between raw internal codestreams and installed OpenJPH tools. Only these
aggregate results are public; external payloads and diagnostics remain outside
the repository.

### HTJ2K DS0 qualification

#### Bounded DS0 result

The `layer2/conformance-jpeg-2000` suite at revision 25 (first qualified at
revision 20) and `jpeg-2000/conformance@15444-4-2024-ed4` pack qualify all
sixteen selected Profile-0/Class-0 HTONLY points and, since P5 increment 4b,
its two HTMIX points, so the default run qualifies 18 of 18. The declared
`M_MAGB=27` and HTIRV `M_MAGB=26` select the same `B_MAGB` variants as the
earlier `M_MAGB=18` claim: no revision-25 derived-set variant has a `B_MAGB`
above 18 (the only catalogue variant above it is the JPH rendered
`file7_b19`), so decoding of larger values rests on project-authored tests.
This is the selected derived-set claim, not general Part 15 or JPEG 2000
conformance.

| Selected HTONLY point | Qualified native output |
|---|---|
| P0.01, P0.11, P0.12, P0.16 | Existing bounded lossless component output |
| P0.02 | Single subsampled component grid, on the general Part 1 path |
| P0.03, P0.15 | Full-resolution component-zero ROI window, on the general Part 1 path; the required choice alternative, not both alternatives |
| P0.04 | Irreversible RLCP component zero, reduction three, before inverse ICT through the domain adapter |
| P0.05 | Sampled scalar-derived PCRL component zero, reduction three, on the general Part 1 path |
| P0.06 | Heterogeneous sampled-RPCL ROI component zero, reduction three, on the general Part 1 path |
| P0.07 | Tile-zero/component-zero window with effective tile progression, on the general Part 1 path |
| P0.08 | Heterogeneous reversible CPRL component zero, reduction five, on the general Part 1 path |
| P0.09 | Irreversible component zero, reduction two, on the general Part 1 path |
| P0.10 | Subsampled multi-tile component zero before inverse RCT through the domain adapter |
| P0.13 | High-component native component zero before inverse RCT through the domain adapter |
| P0.14 | Reversible component zero, reduction two, before inverse RCT through the domain adapter |

Each row retains the independently documented admission, resource, selection,
precision and presentation limits below and in the
[decoder profile contracts](decoding-profiles.md). Passing a selected
component request does not make all-component inspection, full-image decode,
rendered output or a JPH wrapper supported. The runner selects the locked
variant and compares logical samples with the catalogue's normalisation and
inclusive limits; it does not classify support by corpus identity.

Structural regression evidence is separate: 40 derived-profile HTJ2K, 20 JPH,
24 Part 1 and 9 JP2 inspection cases have zero unexpected results. These
93 cases exclude the unrelated Annex H Part 2 cohort and the separate
HT class1hf-profile1 point. Inspection proves neither pixels nor complete
mixed-packet validity. In particular, the existing bounded packet validator
skips CAP Mixed declarations even when effective COD/COC is homogeneous HT.
The two HTMIX points decode on the general Part 1 path, as the results below
record.

#### Revision-25 derived-set results

Suite revision 25 also contracts the Class 1 derived points of DS0, DS1 at
Profile 1 for Classes 0 and 1, and the Class 1HF `hifi_ht1_02` records. Since
P5 increment 4b the lock claims all four sets in both coding modes, with the
same `M_MAGB` claims (catalogue `58011c9c258b9d5adae08c2202908b1b64fd728d`;
the exact codec revision is in that increment's pull request):

| Set | Points | Qualified |
|---|---|---|
| DS0 Class 0 | 16 HTONLY, 2 HTMIX | 18 |
| DS0 Class 1 | 35 HTONLY, 5 HTMIX | 40 |
| DS1 Class 0 | 7 HTONLY | 7 |
| DS1 Class 1 | 17 HTONLY | 17 |

At P5 increment 4a six of these points were refused, not compared out of
their limits: a native HTJ2K route admitted the codestream and refused the
request, the bounded six-level reduced route reduction three of P0.06 HTMIX,
P1.02 and P1.03, and the component-grid route the all-component request of
P0.10 at Class 1, and neither handed it to the general Part 1 path. The
request-level fallback now serves them there:

| Point | Peak error (limit) | MSE (limit) |
|---|---|---|
| P0.06 HTMIX, Class 0 | 28 (109) | 46.65 (743) |
| P0.10 Class 1, components 0–2 | 0 (0) each | 0 (0) each |
| P1.02 | 28 (35) | 40.61 (74) |
| P1.03 | 27 (28) | 15.72 (18.8) |

The P0.15 HTMIX choice group now passes through its full-resolution window
alternative, at peak/MSE 0/0, which the native window route had refused;
every other output is unchanged from increment 4a. P0.15 and every Class 1
HTMIX point, including the whole-image P0.06 components, qualify on the
general Part 1 path. The three Class 1HF `hifi_ht1_02` HTJ2K records
(`B_MAGB` 14, HTIRV, minimum `M_MAGB` 20) pass within their limits.

#### Admission and route evidence

The native HTONLY admission foundation is qualified separately from structural
syntax and packet validity. Project-authored 8 × 8 inputs mutate only the
structured `Ccap^15` value and decode through the ordinary public native API.
The `0x2000` declaration-only multiple-set permission reproduces every expected
sample exactly; declaration-only ROI, heterogeneous and irreversible
permissions exercise the same effective-mechanism boundary in codestream
tests. This calibration selected permission widening because the unchanged
packet contribution contains one effective HT coding set and the existing HT
entropy and reconstruction route already produces exact pixels.

Negative synthetic cases keep the stages distinct. A SINGLEHT declaration over
an actual second HT set is an invalid CAP contradiction before support
admission, including when the sets span tile parts. With multiple sets
permitted, the same actual mechanism is structurally valid but remains an
unsupported native mechanism and cannot modify caller-owned output. This
includes a later zero-byte second Cleanup-set announcement after the first
non-empty set; leading zero-byte placeholders do not count as actual sets. A maximum
checked-pass-count sequence proves native admission consumes every packet but
retains only two set records before rejecting multiplicity. Actual RGN use,
heterogeneous tile-header coding, irreversible coding, HTMIX/HT-declared
population modes and excessive cleanup magnitude bounds remain fail closed.
These tests qualify only admission to the existing bounded lossless HT decode;
they do not qualify other Part 15 mechanisms or claim general conformance.

Project-authored native-grid tests cover horizontal, vertical and two-axis
subsampling, odd non-zero reference origins, native-plane dimensions and exact
three-level reversible reconstruction. Effective COC/QCC tests deliberately
replace the raw irreversible defaults with reversible component state and vary
guard bits while preserving the coefficient-transfer bound.
Six-layer fixtures cover all 24 packets with SOP/EPH and reject a late EPH
contradiction. Adjacent progression, layer, MCT, precision, decomposition,
block-style and multi-tile shapes remain outside the single-component profile.
Explicit precinct tests distinguish one absolute native precinct from the
larger reference grid and reject actual multi-precinct grids. Valid JPH wrappers
remain unsupported by inspection, shape and decode, without publishing samples.

The matching three-component MCT grid branch has separate project-authored
fixtures with two LRCP layers and four tiles. Non-zero image/tile origins,
asymmetric sampling and clipped right/bottom edges reconstruct exact native
component-zero samples before inverse RCT. Packet validation covers all three
components while entropy reconstruction selects only zero. Tests reject
non-matching grids and formats, non-aligned tile phases, wrong MCT/progression/
decomposition/layer state, duplicate parts, tile-header overrides, excessive
sample and tile counts, excluded presentation and selection requests, and JPH.
Owned, shape, retained-workspace and padded caller-planar results agree;
truncation and a last-tile entropy error leave caller storage untouched.
The locked DS0 P0.10 representative comparison qualifies 4,096 native samples
at peak error 3 and MSE 0.459716796875 within 10 and 2.84. This is bounded
component-output evidence, not full RGB support or a general conformance claim.
Public inspection,
shape, owned, caller-retained HT workspace and caller-planar routes agree on
the admitted request; padding is preserved. Wrong phase, empty or oversized
grids, excluded requests, undersized target geometry, truncated input and a
late entropy failure reject without partially publishing caller samples.
A 3,600-case synthetic placeholder-length matrix varies the first pass and
announced pass count, then checks the next header bit exactly. No protected
input or reference sample participates in these ordinary tests.

Project-authored Layer 1 coverage also qualifies the reduced HT component
requests independently of protected DS0 material. A 49 × 49 RGB fixture uses
reversible RCT and five reversible 5/3 levels; the component-0 request at two
discarded levels meets the kept admission predicate and the domain adapter
returns the 13 × 13 transformed plane in both component domains. A separate
odd 17 × 37 fixture uses five irreversible 9/7 levels in exactly one unsigned
8-bit unit-sampled component without MCT and one main-header scalar-expounded
QCD with varied per-subband steps; the predicate refuses it as an unsupported
wavelet transform and the general path decodes it. Both outputs are pinned by
the digests of the retired branches (see [retired routes](#retired-routes)).
Metadata, component descriptors, owned planar output and caller-owned planar
output agree, and the full one-level reversible HT MCT regression still
reconstructs RGB after inverse RCT.

Negative cases of the predicate cover all-components and other-component
requests, full and nearby reduced resolutions, regions, tiles, layer limits,
interleaved output, reserved or short-step quantisation, missing irreversible
permission, cross-branch component/MCT envelopes, ROI, HTMIX and other
irreversible shapes. Metadata and component-descriptor queries reject a
packet-header or QCD contradiction even when other header declarations match
the bounded shape, and caller sentinels remain unchanged after target
validation and entropy failures. An otherwise matching empty-packet
codestream declares 32,768 × 32,768 SIZ geometry and proves that the 16 Mi
reduced-sample limit is enforced before packet state or output allocation.
Inputs and requests just outside each predicate, a CRG segment, a
quality-layer limit or four decomposition levels, keep their image-domain
answer from the general path.

The standards route is ISO/IEC 15444-15:2019, clauses 6.1 and 8.3, Annex A,
A.1–A.4, and Annex B, B.3, PDF pages 10, 31 and 35–41, at retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`, plus ISO/IEC 15444-1:2024, Annex
A, A.6.1 and Table A.15, PDF pages 46–48, at retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. All mutations, samples and
assertions are project-authored.

The six-level irreversible HT admission predicate is checked on synthetic
fixtures at 17×37 and 145×137, with twenty-layer RLCP packets that delay
first contributions by resolution and main QCC overriding component zero and
the unselected components. Malformed unselected quantisation and a malformed
final packet fail admission before any description is published, and marker
work is counted linear. In both component domains the domain adapter
reproduces the digests that the retired branch returned at 17×37, 145×137,
529×401 and 1025×769, grids with clipped precinct edges on which that
branch's output had been compared with an independently assembled
coefficient-domain oracle through three 9/7 synthesis levels.

The heterogeneous reversible reduction-five and scalar-derived sampled
reduction-three envelopes no longer have bounded branches. The general path
reproduces the digests that the retired branches returned on their oracle
fixtures, 65×97, 513×257 and 4129×65 for the first, with every 8, 12 and
16-bit signed and unsigned format of component zero, and 65×97, 529×401,
2057×65 and 1033×65 for the second. Public tests cover metadata, descriptor
and executor agreement, signed padded caller rows, entropy failure atomicity,
full-image separation, JPH and neighbouring requests; a damaged late packet is
described from the headers and refused by the decode without touching caller
storage. Locked P0.08 compares signed 12-bit component zero at reduction five
after the existing arithmetic scale to its signed 8-bit reference, and locked
P0.05 uses its unchanged component-zero reduction-three contract; no
protected samples enter ordinary tests.

The general Part 1 path qualifies P0.06, which the retired heterogeneous
reduced ROI branch once served. Synthetic RPCL fixtures enumerate actual
reference-grid precinct origins for all four sampled components, with
distinct quantiser guards, per-subband exponents and mantissas, and main/tile
Maxshift precedence. Odd 65×97, 529×401 and 2057×65 grids, one/three/four
layers, 128/256 precincts, native 8/12/16-bit signed and unsigned output and
effective shifts 1/3/9 are compared with an independently assembled
coefficient-domain oracle through three 9/7 levels, with the reconstruction
parameter one half for ROI coefficients. The synthetic 529×145 grid counts
exactly 144 packets with all unselected components present; the main RGN and
unselected quantisers leave component zero unchanged, and a SINGLEHT
contradiction in this shape is invalid while a permitted MULTIHT set is not.
Public metadata, descriptors, owned and padded caller-owned output agree.
Entropy failure and a damaged late packet preserve caller sentinels. The locked P0.06
comparison keeps its unsigned 12-bit native plane until the established
Class-0 arithmetic scale to the 65×17 unsigned 8-bit reference; limits remain
109/743. No protected sample enters the ordinary tests.

High-component HT fixtures independently enumerate adjacent RLCP/CPRL volumes
for 4/9/255/256/257 components, including the one-byte end-256 POC sentinel and
two-byte component-256 COC/QCC/RGN selectors. Every component contributes
nonzero data. Per-component blocks, guards and exponents, empty high subbands,
odd grids through 64×64, signed and unsigned 8/12/16-bit output and unselected
ROI shifts 1/3/7/11/15 exercise complete packet validation. A separately
assembled coefficient plane and 5/3 oracle prove selected native output.
ROI-extended magnitude widths are checked on every contribution; existing
sign/threshold restoration is checked separately, not applied to component
zero. Corrupt discarded entropy and changed discarded formats cannot alter
selected output. Malformed unselected quantisers/packets, counted linear marker
visits and zero structural calls for oversized grids guard failure behaviour.
Two-layer contradictory SINGLEHT fixtures remain invalid before unsupported
native layer, cleanup-bound or ROI-selection/shift declines, including shifts
21/22 across the header width thirty boundary, the legal maximum shift 37 and
maximum reversible exponent 31. The same packets with MULTIHT signalling are
structurally valid but still fail native admission. Public inspection,
shape, owned/workspace decode and padded caller output agree; bad packets,
selected entropy failures, excluded requests and JPH preserve caller storage.
The locked P0.13 full native component-zero comparison remains exact at 0/0.

HT ROI window tests construct coefficients and packet schedules without
external imagery and compare the general Part 1 path's component-zero window
with a window synthesised directly from the authored coefficients.
Signed/unsigned 1/4/8/12/16-bit outputs and shifts 1/3/7/15 exercise
background and ROI coefficients, signs, threshold neighbours, guard alignment,
clipping and small tile axes. Odd grids, 32/64 blocks, one/eight layers,
inline SOP/EPH, QCC precedence and empty trailing parts with TLM exercise the
packet walk; inspection of a maximum 64-tile grid visits each of its 1,024
packets once, and SINGLEHT contradictions stay invalid. Public tests compare
metadata, descriptors, owned and padded caller output on the general path;
entropy failures leave caller storage unchanged. The locked P0.03 and P0.15
full-resolution windows each compare 16,384 samples at peak/MSE 0/0 within
unchanged 0/0 bounds. Their alternative reduced outputs are not claimed.

The tile-progression window tests cover the locked P0.07 HTONLY component-zero
window: 16,384 samples at peak/MSE 0/0 within the unchanged 10/0.34 limits, on
the general Part 1 path. Project-authored coefficient planes cover
8/12/16-bit signed/unsigned formats, 32/64/128-sample tiles, one/two/eight
layers, all three resolution-prefix splits and optional SOP/EPH, and the
expected window is synthesised directly from authored coefficients, without
external pixels. A 256-tile probe checks the exact packet count and bounded
tile-local marker work of the inspection walk; excessive grids stop before
packets. Late malformed packets and premature POC use fail that walk,
neighbouring coding, quantisation, ROI, MCT and POC headers fall outside the
envelope, and SINGLEHT contradictions are invalid at inspection. This is
neither HTMIX support nor a general conformance claim.

The codec-owned derived-set runner consumes the pinned catalogue derived-set
contracts and the capability claim in `testdata.lock.toml`:

```sh
python3 scripts/run-layer2-derived-set.py \
  --testdata /path/to/emuella-testdata \
  --derived-set DS0 --profile 0 --compliance-class 0
```

The selectors go together and default to DS0, Profile 0, Class 0; the runner
refuses a set the lock does not claim. The claim lists its derived sets, a
reversible `M_MAGB` of 27 and an HTIRV `M_MAGB` of 26, which ISO/IEC 15444-4
6.4 permits to differ, and `HTONLY` and `HTMIX` as supported coding modes.
The HTIRV limit holds for irreversible HT tile-components with up to five
decomposition levels and falls by one for each deeper level (ISO/IEC 15444-15
8.7.3; see the limits in `general-part1-decode.md`), so the HTIRV claim stops
at five levels; deeper ones are tracked by
[emuella-j2k#171](https://github.com/emuella/emuella-j2k/issues/171). Because DS0 is a subset of
DS1, each HT set a subset of its HM set, and each compliance class's
guarantees include the lower class's (ISO/IEC 15444-4 6.1), a DS1 claim
requires the DS0 claim of its class, a Class 1 claim requires the Class 0
claim of its set and profile, an `HTMIX` claim requires `HTONLY`, and every
set must contain HTONLY cases.

The runner reads each variant's CAP marker: Ccap^15 bit 5 marks a codestream
that may be HTIRV, and bits 0 to 4 give its `B_MAGB` (ISO/IEC 15444-15 A.3.7),
which must equal the catalogue's or the run fails. For every case in a claimed
mode, it selects the variant with the greatest `B_MAGB` not exceeding the
`M_MAGB` claim that applies to that variant; a case with no such variant is
not applicable. Class 1 cases each compare one component and may share one
input. The runner resolves the selected point to exactly one scalar or choice
reference contract of the set's class and profile and applies the variant's
final inclusive error limits. Choice alternatives remain alternatives and
their catalogue minimum determines qualification. Each aggregate in a
record's `aggregate_errors` names the decode route that produced it, as the
decoded-pixel worker reports it.

The ordinary invocation executes every applicable case of the supported
coding modes. Every such case must execute within its finite worker timeout
and produce an in-limit native `compare-pgx` result; a decode error,
malformed aggregate, timeout or out-of-limit comparison rejects the
qualification run. `--report-all` also lists the points of a coding mode the
lock marks unsupported as `not-applicable` with a deliberately-unsupported
diagnostic, without invoking the worker for them. It does not turn
unsupported points into passes or required failures.

The general Part 1 path decodes HTMIX ([HTMIX decoding](htmix-decoding.md)),
and the lock claims it. Project-authored mixed signalling, packet admission and
public API tests keep the HT admission predicates kept from retired routes
HTONLY, independently of actual MULTIHT set multiplicity and of the
individually qualified HTONLY request envelopes.

The runner applies the same clean catalogue, exact lock, inventory, archive,
complete-tree, codec checkout and executable-snapshot boundaries as the
inspection journey, and reads CAP markers only from the verified pack. Its
deterministic output contains only case, coding-mode, input, `B_MAGB` and
HTIRV identities, factual aggregate errors, diagnostics and final
qualified/rejected/not-applicable counts. Inputs, PGX references and decoded
pixels remain in the authorised store and process memory and are never printed
or persisted. The self-contained orchestration tests create only temporary,
project-authored fixtures and do not open the protected pack.

### Decoded-pixel canary

The Part 1 decoded-pixel Layer 2 journey consumes catalogue-owned
`decoded_pixel_comparison` scalar cases and choice groups. Scalar cases bind one
codestream to one PGX component reference. A choice group binds one codestream
to alternative output contracts and declares how many alternatives must pass.
The runner selects either one record by ID (`--case`, by default the P0.01
canary) or every record of one Part 4 compliance class, Part 1 profile and
decoder family, read from the records' `compliance_class`, `profile` and
`decoder` fields rather than from ID text:

```sh
python3 scripts/run-layer2-decoded-pixel-canary.py \
  --testdata /path/to/emuella-testdata
python3 scripts/run-layer2-decoded-pixel-canary.py \
  --testdata /path/to/emuella-testdata \
  --compliance-class 1 --profile 0 --decoder J2K
```

Class 0 records compare the first codestream component (ISO/IEC 15444-4:2024,
B.2.3.1.2 and B.2.5), so the worker requests component 0 alone. Class 1 and
Class 1HF records compare the decoded image component after any inverse ICT or
RCT the codestream signals (B.2.5), so the worker decodes every component with
`--all-components` and compares the listed one. The runner passes
`--before-component-transform` for every Class 0 record. Where some tile
signals a multiple component transformation that reaches the compared
component, as `emuella_j2k_core::component_domains_differ` reports, the worker
decodes through the partial decoder with `ComponentDomain::Codestream`, which
returns the codestream component before the inverse transformation or refuses
the request; it never compares an image component in its place. Elsewhere the
two domains coincide (ISO/IEC 15444-1:2024 Annex G), so a reduced or windowed
comparison uses the partial decoder and a full-resolution whole-component
comparison keeps the full decode. The runner refuses a Class 0
record for another component, a windowed Class 1 or Class 1HF record, a choice
group outside Class 0 and Class 1HF outside Profile 1. Each attempted
comparison prints its record, input and reference identities, the decode route
that served it, its aggregates and pass state; a comparison the codec cannot
execute prints a typed diagnostic, and each record ends with a
`pass`, `fail` or `error` verdict. A selection exits zero only when every
selected record passes. A Profile-1 claim at Class 0 or Class 1 also needs every
Profile-0 record of that class (C.2.2.1 and C.2.4.1), and Class 1HF is Class 1
with a higher bit-plane guarantee (A.2), so a class claim combines the runs it
depends on.

An HTJ2K record also carries its codestream's `B_MAGB` and the least `M_MAGB`
a decoder needs to qualify on it; other records may not. Before invoking the
worker, the runner reads the record's CAP marker from the verified pack,
requires the `B_MAGB` it states (ISO/IEC 15444-15 A.3.7) to equal the
catalogue's, and refuses the run unless the lock's `M_MAGB` claim that
applies to the codestream, the HTIRV claim when Ccap^15 bit 5 is set and the
reversible claim otherwise, reaches both values.

The outer runner applies the same pinned checkout, inventory, complete-tree,
and executable-snapshot checks as the inspection runner. It invokes one Rust
worker with a finite timeout for each comparison it needs to satisfy. The
worker decodes the selected component and output window at the declared
resolution reduction, parses the PGX reference with
project-authored code, and compares logical samples in memory. Output-window
origins are expressed in the selected output resolution and converted through
checked arithmetic at the worker boundary. Its output is restricted to the
compared component, the decode route, dimensions, sample count, peak absolute
error, mean squared error, limits, and pass/fail state; input, reference, and
decoded pixel payloads are neither persisted nor printed. The route is the
`DecodeRoute::name` that `emuella_j2k_core::decode_partial_with_route` reports
for a request the partial decoder serves, or that
`emuella_j2k_core::decode_with_route` reports for a full decode:
`general-part1` for the general Part 1 path, or
`general-part1-domain-adapter` for its domain adapter. The runner refuses a
name the decoder does not define, a retired route's name included, and its
self-test requires its list to equal the names in
`crates/emuella-j2k-core/src/native_diagnostics.rs`.

With `--caller-owned-output` the runner passes the same flag to the worker,
which serves each comparison that the partial decoder serves through
`decode_partial_into` into planes it sizes from `decode_partial_info` and
`decode_partial_component_info`. It requires both descriptions to equal
those of `decode_partial` for the same request and the caller-owned planes
to equal its output byte for byte, then compares those planes. The record
gains `output=caller-owned`, or `output=owned` for a full-resolution
whole-component comparison that the full decoder serves; the runner refuses
`owned` for an output-window or reduced record. Without the flag the record
is unchanged. The derived-set runner accepts the same flag and passes it
through; each aggregate in its `aggregate_errors` then gains the same
`output` field.

With `--general-only` the runner passes the same flag to the worker, which
then decodes every comparison through the general Part 1 path alone, with
`emuella_j2k_core::decode_partial_general_part1`: the codestream is admitted
by `plan_general_part1_codestream` and decoded by the general Part 1 request
with the record's components, component domain, resolution reduction and
output window, and no quality-layer limit, because no record carries one. The
worker never tries a bounded route. Where the general path refuses, the
comparison fails with the decode error instead of falling back, so the run
shows where the general path does not yet serve a record. The runner refuses
a record that names any route but `general-part1`, and the flag cannot be
combined with `--caller-owned-output`. The derived-set runner accepts the same
flag and passes it through. A forced run is evidence about the general path
for route retirement, not a qualification of the codec: the default run's
routes and verdicts are unchanged.

With `--max-threads N`, N at least one, the runner passes the same option to
the worker, which then sets `DecodeLimits::max_threads` to N for every
decode it makes. The general Part 1 path then decodes tiles, code-blocks and
synthesis on up to N threads; other routes ignore the limit. Threaded output
equals serial output, so a threaded run's record lines must equal those of
the same run without the option, which is how the threaded general path is
checked against the conformance data. Without the option the worker keeps
the facade's default budget, one thread unless the worker is built with the
`parallel` feature, which makes it the size of rayon's global pool. The
derived-set runner accepts the same option and passes it through.

ISO/IEC 15444-4:2024, published conformance-testing authority, Annex B, B.2,
PDF pages 23–28, defines the logical-output preparation and the inclusive peak
and mean-squared-error comparison. Annex C, C.2.1.1–C.2.1.3 and Table C.1, PDF
page 31, identify this Class-0/Profile-0 mapping and assign zero to both limits.
The reviewed transcription used for the contract was retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7` (reviewed bundle
`7b3d8d60cd4d4f6c056cd108d928b7f99f492aa9`). Exactness therefore applies to
corresponding logical samples for this case, not to file bytes.

The P0.03 and P0.15 choice groups each record two alternative component-0
outputs. One uses an upper-left 128 × 128 window at full resolution; the other
uses a 128 × 128 output after one resolution reduction. Both are signed 4-bit
comparisons with inclusive limits 0/0, and each group requires at least one
alternative to pass. Alternative outputs are choices rather than cumulative
requirements. The original Part 1 P0.03 and P0.15 canaries qualify through
their full-resolution windows on the general Part 1 path, at peak/MSE 0/0
over 16,384 samples each; the runner stops once a group has its minimum number
of passing alternatives, so their one-level-reduced alternatives, which
qualified them before P4 increment 2, are no longer attempted. This is
separate from their derived
HTONLY DS0 counterparts: both HTONLY points qualify through full-resolution
ROI windows on the general Part 1 path, as documented in the HTJ2K DS0 section
above. Neither
result transfers admission to the other coding mode or promises both choice
alternatives, general full-image decode or rendered output.

Scalar cases and choice-group alternatives admit zero through five discarded
resolution levels. P0.14 exercises the two-level boundary: the single-tile
unsigned 8-bit codestream signals a reversible MCT and five reversible 5/3
decomposition levels, while the component-mode oracle selects transformed
component 0 before inverse RCT. The admission predicate of the retired bounded
route is kept: the domain adapter decodes component 0 at 13 × 13 on the general
Part 1 path before inverse RCT, in either requested component domain. Rendered
reduced-MCT output, other decomposition counts, progression changes, component
overrides, packet relocation, ROI, registration and inline packet markers fall
outside the predicate and receive the general path's answer in the requested
domain. Annex C, C.2.1 and Table C.1 assign the component-0 reference and
inclusive limits 0/0.

P0.04 exercises the scalar three-level boundary: an origin-aligned, one-tile,
three-component unsigned 8-bit J2K codestream uses irreversible 9/7 coding,
MCT, six decomposition levels, 20-layer RLCP, 128 × 128 precincts, termination
on every classic Tier-1 coding pass, and main-header QCD/QCC. Its component-0
comparison remains before inverse ICT. The admission predicate of the retired
bounded route is kept, and the domain adapter serves the requests it admits
before inverse ICT, in either requested component domain. Other precinct,
layer, code-block-style, component-coding, tile-header quantisation, ROI,
packet-relocation, inline-marker, sampling, component-selection, reduction,
tile and coding-style shapes fall outside the predicate and receive the
general path's answer in the requested domain.

P0.05 exercises a separate scalar three-level boundary with heterogeneous
component coding styles. Its one origin-aligned tile has four unsigned 8-bit
components, bounded 1×1/2×2 sampling, seven-layer PCRL progression, default
precincts, no MCT, and main-header COC plus QCD/QCC. Packet traversal resolves
each component's effective decomposition count and quantisation while still
reconstructing only irreversible component 0. The general Part 1 path now
serves the point; the retired bounded route admitted exactly this shape, with
175 packet headers, and excluded other COC patterns, multiple precincts, POC,
ROI, tile-header overrides, regions, quality-layer limits, component
selections and reductions. Its 128 × 128 oracle uses the inclusive lossy
limits from Table C.1: peak error 54 and mean-squared error 68.

P0.06 extends that scalar three-level boundary to the exact four-component
RPCL shape carrying both heterogeneous coding styles and ROI precedence. Its
one 513 × 129 tile has unsigned 12-bit components with 1×1/2×1/1×2/2×2
sampling, four layers, six decomposition levels, default precincts, no MCT,
main-header COC plus QCD/QCC, and a component-0 Maxshift assignment of eleven
overridden by tile zero with the effective shift nine. Packet traversal uses
the component-specific styles and quantisation across exactly 112 packet
headers, and component-0 coefficients are realigned before irreversible
dequantisation. The decoded native 12-bit plane is reduced to the 8-bit PGX
comparison precision with the simple arithmetic bit-depth scaling required by
ISO/IEC 15444-4:2024, B.2.3.1.5. The general Part 1 path now serves the
point; the retired bounded branch excluded other RGN assignments or
precedence, COC/QCC patterns, packet shapes, component selections, reductions
and quality-layer limits. The point's 65 × 17 oracle uses the inclusive
Table C.1 limits: peak error 109 and mean-squared error 743.

P0.09 exercises the same two-level scalar boundary with an irreversible 9/7
codestream. Its unsigned 8-bit component-0 oracle is 5 × 10 samples and uses
the inclusive lossy limits from Table C.1: peak error 4 and mean-squared error
1.47. The existing reduced irreversible component path satisfies that contract
without widening decoder admission.

The comparison worker also accepts the unsigned PGX reference-header spacing
variant used by the Profile-0 ETS: exactly one blank sign position may appear
between the byte-order field and an unsigned decimal precision. Other empty
fields, repeated separators, tabs and malformed numeric fields remain invalid;
this is a bounded ETS compatibility rule rather than general whitespace
normalisation. The canonical PGX grammar is ISO/IEC 15444-4:2024, Annex B,
B.2.6–B.2.6.1, PDF pages 26–27. P0.16's component-0 reference and exact limits
are defined by Annex C, C.2.1 and Table C.1, PDF page 31. The reviewed
transcription was retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`.

#### Part 1 J2K class results

P3 increment 6 ran every Part 1 J2K record of suite revision 23 through the
public decoder. The per-record identities, routes, aggregates and verdicts,
with the exact codec and catalogue revisions, are in emuella-j2k pull
request 173. In summary:

| Class and profile | Records passing | Claim |
|---|---|---|
| Class 0, Profile 0 | All 16 | Claimed; routes and outputs unchanged |
| Class 0, Profile 1 | P1.01 and P1.07 of 7 | Not claimed: P1.02, P1.03, P1.05 and P1.06 need reduced, and P1.04 reduced or windowed, decode of inputs that only the general path admits |
| Class 1, Profile 0 | 32 of 35 | Not claimed: the three P0.08 components need a one-level reduction of a general-path input |
| Class 1, Profile 1 | All 17 | Not claimed until Class 1 Profile 0 passes |
| Class 1HF, Profile 1, J2K | All 3 | Not claimed until Class 1 passes |

P4 increment 1 added whole-image reduced-resolution partial decode and the
codestream component domain to the general path. On the same suite revision,
with the exact codec and catalogue revisions in that increment's pull request:

| Class and profile | Records passing | Claim |
|---|---|---|
| Class 0, Profile 0 | All 16 | Claimed; routes and outputs unchanged |
| Class 0, Profile 1 | All 7 | Claimed. P1.02, P1.03, P1.05 and P1.06 are served reduced, and the P1.04 choice group by its three-level reduced alternative, on the general path in the codestream domain; P1.01 and P1.07 are unchanged |
| Class 1, Profile 0 | All 35 | Claimed. The three P0.08 components are served at a one-level reduction on the general path; the other 32 records keep their routes and outputs |
| Class 1, Profile 1 | All 17 | Claimed; routes and outputs unchanged |
| Class 1HF, Profile 1, J2K | All 3 | Claimed for the three J2K records; routes and outputs unchanged |

At that revision the P1.04 full-resolution windowed alternative was
unsupported, because general-path partial regions were not served, and the
choice group passed through its other alternative. Bounded DS0 was unchanged.

P4 increment 2 added region, tile and quality-layer-limited partial decode to
the general path. On the same suite revision, with the exact codec and
catalogue revisions in that increment's pull request (emuella-j2k pull request
176), every record above still passes: Class 0 Profile 0 16 of 16, Class 0
Profile 1 7 of 7, Class 1 Profile 0 35 of 35, Class 1 Profile 1 17 of 17 and
the three Class 1HF J2K records. The P0.03, P0.15 and P1.04 choice groups now
pass through their full-resolution 128 × 128 windows on the general path:
P0.03 and P0.15 at peak/MSE 0/0, and P1.04 at peak error 1 and MSE 1/8192,
within its limits. Bounded DS0 still qualifies all 16 HTONLY points, with 2
HTMIX points not applicable.

On that revision the general path serves every Class 0 Profile 1 and Class 1
Profile 1 record, 26 Class 1 Profile 0 records, and the P0.03, P0.10, P0.13
and P0.15 Class 0 Profile 0 records; P0.10 and P0.13 signal the reversible
component transformation, so their codestream-domain comparisons go through
the partial decoder. The other Class 0 Profile 0 records keep their partial
or full-image routes, and the Class 1HF records and nine Class 1 Profile 0
records keep the profile-scoped full decode with every component decoded. The
three HTJ2K Class 1HF records belong to HTJ2K qualification.

P5 increment 4 repinned the lock to suite revision 25 (catalogue
`58011c9c258b9d5adae08c2202908b1b64fd728d`; the pack is unchanged). Every
record above still passes with the same counts, and the three Class 1HF
`hifi_ht1_02` HTJ2K records pass under the HTIRV `M_MAGB` claim of 26, at
peak errors 32, 21 and 27 against limits 47, 36 and 42. The rendered
`jp2/file3` contract still passes. The per-record results, with the exact
codec revision, are in that increment's pull request. After the HTJ2K
request-level fallback of P5 increment 4b, every record above, the three
HTJ2K Class 1HF records and the rendered `jp2/file3` contract still pass with
the same counts.

P7 increment 4 repinned the lock to suite revision 26 (catalogue
`86f6c983d4383d108e8abf6544f9668789771c3a`; the pack is unchanged). That
revision only adds the [Annex H table](#annex-h-measurements). The inspection
run, all four derived sets, the records above for both decoder families and the
rendered comparisons give the counts of revision 25.

P7 increment 5 repinned the lock to suite revision 27 (catalogue
`eb683963cd35dc0ade1a1a9bc865d68cc41632cd`; the pack is unchanged). That
revision only orders the references of the Annex H table anew and records the
order of each case. The inspection run, all four derived sets and the rendered
comparisons give the same counts again.

P9 increment 3b repinned the lock to suite revision 28 (catalogue
`503d2d21831e1ea894c923ad41b1904abe047c92`; the pack is unchanged). That
revision only adds the [table of JPX files](#annex-h-jpx-files). The inspection
run, all four derived sets, the records above for both decoder families, the
rendered comparisons and the Annex H codestreams give the results of revision
27.

P14 increment 2b moved the lock to catalogue
`140f83b429db0b6e50ed855909dfe3868e01d3e9`. The suite, still at revision 28, and
the pack are unchanged: that commit only completes the citations of the JPX table
and makes the catalogue's schema refuse a feature that is named twice. The
inspection run gives the same counts.

### Mapped JP2 presentation

The [mapped presentation matrix](jp2-presentation.md#independent-acceptance-evidence)
qualifies U8 greyscale/RGB palettes, direct/palette/mixed mappings, independent
source/column/channel permutations, channel-defined order and straight RGBA
from direct or palette opacity. It uses independently stated display vectors,
including a literal-packet fixture without an encoder. Both scalar and parallel
runs cover shape, rendered descriptors, native separation, planar/interleaved
owned output, padded caller adapters and rejection atomicity. Output-size
preflight, malformed metadata, valid unsupported neighbours, out-of-table
indices and late entropy failure have distinct tests. Existing high-precision
greyscale and JPH contracts below are not widened by
those results.

### Direct high-precision greyscale

Rendered direct high-precision JP2 greyscale, which the general presentation
serves since the bounded route was retired, is qualified in Layer 1 by
one project-authored in-memory 7 × 3 fixture parameterised over 9, 12 and 16
bits. Its odd plane includes `0`, `1`, the values immediately below, at and
above the unsigned midpoint, and the two greatest values at each precision.
The test compares logical values and little-endian bytes between native
component and rendered output, checks declared precision, unsigned storage,
greyscale presentation, unused high bits and rendered component provenance,
and exercises owned decode, shape discovery, planar and one-channel
interleaved layouts, and caller-owned decode.

The companion matrix covers JP2/SIZ precision and sign mismatch, missing or
contradictory varying-precision metadata, signed greyscale, wrong or mixed
component shapes, unequal sampling, nonzero CRG, MCT, multiple tiles, palette,
component mapping, channel definition, ICC, unrecognised colour
specifications, multiple codestreams and JPH; caller-owned sentinels prove
that each of these fails before mutation. The general presentation renders the
neighbours whose codestream the general Part 1 path admits as greyscale at
their own precision: precision 17, an all-zero CRG, a non-zero origin, one
decomposition, the raw J2K codestream and an additional colour
specification after the first. No protected corpus or external codec
participates in these
tests.

### Rendered parts of an image

The [general presentation's](jp2-presentation.md#parts-of-an-image) Layer 1
suite takes parts of every file that it renders. `parts::agree` in
`emuella-j2k-test-support` runs with each of them, and compares

- the whole image, two of its corners and regions between with the same part of
  the whole rendered image;
- every reduction, from all layers and from the first, with the whole render of a
  second file, whose codestream is written losslessly from the components that
  `decode_partial` gives for the same request, and which keeps the first file's
  boxes; and
- regions of each of these with the same part of its whole image.

Shape discovery and caller-owned output are held to the owned image in each case.
Further tests sweep the windows and tiles of images whose origins, tile grids and
sampling are not aligned, with HT and irreversible coding, and cover requests
that name no part, limits, damage inside and outside the part, components without
a sample at a resolution, and palette indices outside the table.

A second suite holds sYCC to an oracle, on one project-authored in-memory
129 × 65 JP2 fixture. It has reversible 5/3 coding with two decomposition
levels, one tile, Y sampling at 1×1 and Cb/Cr sampling at 2×2. Non-linear
algorithmic planes include periodic 0, 255 and 128 anchors. An independent test
oracle applies the selected binary64 conversion, rounding and clipping without
calling the production renderer.

The x partitions 0, 31, 64 and 129 and y partitions 0, 17, 32 and 65 form nine
requests. Their planar and interleaved results stitch to the full rendered
image, and each request equals the corresponding full-frame crop. Focused
65,33 + 17×9, edge 127,63 + 2×2 and full-frame requests cover preceding
co-sited chroma at odd starts and held chroma at odd image edges. Shape, owned
decode and caller-owned decode agree; output descriptors carry absolute
origins, unit separation and no source-component identity. Absent and all-zero
CRG forms are equivalent.

The work counts of the focused request show that it decodes fewer code-blocks and
synthesises fewer samples than the whole image. A matrix of files a step from the fixture
covers invalid regions and option combinations, incompatible SIZ and coding
shapes, CRG variants, MCT, multiple codestreams, indirect or additional colour
metadata, unrecognised metadata, malformed container and codestream boundaries,
and 9/7. A file that `decode` renders has its part compared with the whole; every
other one is refused with the caller's storage as it was.

The project authority is ISO/IEC 15444-1:2024, clauses A.5.1, A.9.1, B.1–B.3,
I.5.3.1.1, I.5.3.3 Table I.10 and J.14, retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`, reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`. ISO/IEC 15444-4:2024, Annex G,
is the rendered comparison authority, retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`, reviewed bundle
`7b3d8d60cd4d4f6c056cd108d928b7f99f492aa9`. Tests and prose are
project-authored and do not reproduce standards expression.

### Rendered Annex G comparison

The rendered-pixel Layer 2 journey consumes only the catalogue-owned
`rendered_pixel_comparison` plan and its exact locked inventory:

```sh
python3 scripts/run-layer2-rendered-pixel.py \
  --testdata /path/to/emuella-testdata
```

`--case ID` runs one Annex G plan case and refuses an ID the plan lacks;
without it the runner runs every JP2 `cases` and JPH `jph_cases` contract.
Each JPH case selects the variant with the greatest `B_MAGB` that does not
exceed the declared `M_MAGB`, and is reported `status=not-applicable` when no
variant qualifies. `--m-magb N` declares a lower `M_MAGB` than the default,
the smaller of the lock's `m_magb` and `htirv_m_magb` claims, so that a run
confirms the lower variants; a declaration above that default is refused.
Running at the default and at 15, 12 and 11 exercises every variant of suite
revision 25. Full-image JPH cases reuse the JP2 TIFF references; a JPH case
with a `component` compares that reconstructed image component with an 8-bit
PGM reference through the `compare-component-pgm` worker.

The lock's `[rendered_pixel_qualification]` table lists in
`restricted_icc_cases` the cases whose restricted ICC profile the codec does
not render. The list is empty now that the codec renders the profiles of JP2
and JPH files 5, 7 and 8. Each listed case must name a plan case and must be
refused by the worker with exactly `refused=unsupported feature=ColorModel` and exit status
2; the report shows it as `status=blocked reason=restricted-icc`, not as a
failure. A blocked case that renders, or a refusal of any other case, is a
runner error. [JP2 presentation](jp2-presentation.md#annex-g-qualification)
states the qualification claims.

For an already authorised local JP2 or JPH file and its reference, the
underlying workers may be invoked directly from the codec checkout. These
commands do not acquire inputs:

```sh
cargo run --release -p emuella-j2k-cli -- compare-rendered-tiff-rgb image.jp2 reference.tif \
  --width 480 --height 640 --components 3 --peak-error-limit 4
cargo run --release -p emuella-j2k-cli -- compare-component-pgm image.jph reference.pgm \
  --component 0 --width 256 --height 256 --peak-error-limit 0
```

The runner applies the same exact catalogue lock, clean tracked checkout,
complete inventory, archive, materialised-tree, verified build and
private execution-snapshot checks as the inspection journey. It resolves and
verifies both inventory paths before invoking the dedicated
`compare-rendered-tiff-rgb` worker with a finite per-case timeout. Bound mode
does not accept an arbitrary executable. Missing data follows the locked
suite's failure policy; neither runner nor worker acquires, copies or falls
back to other inputs or decoders.

The rendered worker reads bounded JP2 or JPH and TIFF files into process
memory and calls only the ordinary full-frame rendered decode API with
best-effort fallback disabled. It requires the decoded result to be
interleaved unsigned greyscale or RGB at the declared positive dimensions, of
1 to 32 bits. Eight-bit RGB is compared as decoded; other precisions are
projected to 8 bits as `round(255 x / (2^B - 1))` with halves upwards, and
greyscale is repeated into R, G and B, because every Annex G reference is
8-bit RGB whatever the file's depth or component count. An
`Unsupported` decode is reported as `refused=unsupported feature=NAME` with
exit status 2 instead of an aggregate record. Both workers decode through
`decode_with_route` and name the route that produced the image in each
record, as `route=NAME`; the runner prints it for every compared case and
refuses a name the decoder does not define.

With `--general-only` the rendered runner passes the same flag to both
workers. The rendered worker then renders through the general presentation
alone, with `emuella_j2k_core::decode_general_presentation`, and the
component worker decodes all components through the general Part 1 path
alone, in the image domain. Neither falls back to a bounded route where the
general path refuses: an `Unsupported` refusal is reported as for any other
case, and the runner refuses a record whose route is not `general-part1`.
With `--max-threads N` the rendered runner passes that option to both
workers, which use it as the decoded-pixel worker does.

The component worker decodes the JP2 or JPH file in component mode, planar,
selects the named reconstructed component, which must be unsigned 8-bit at
the declared dimensions, and compares it with a binary `P5` PGM whose maximum
value is 255 and whose sample bytes exactly fill the declared raster. Its
output replaces `components` with `component`. The reference parser is a
narrow classic-TIFF reader: `II` and `MM` byte orders are admitted; there is
exactly one IFD; and RGB, chunky, three-sample, 8/8/8 data is stored in one or
more whole-row strips whose logical order may differ from physical file order.
Strips may be uncompressed with an absent/default Predictor 1, or use TIFF LZW
compression with horizontal differencing Predictor 2. LZW decoding is bounded
by each strip's declared logical byte count, uses the TIFF early code-width
transition, requires explicit clear and end codes, and reverses horizontal
differences independently on every row and RGB channel. Required pixel tags are
`ImageWidth`, `ImageLength`,
`BitsPerSample`, `Compression`, `PhotometricInterpretation`, `StripOffsets`,
`SamplesPerPixel`, `RowsPerStrip`, `StripByteCounts` and
`PlanarConfiguration`. The inert baseline tags `NewSubfileType`, `FillOrder`,
`Orientation`, `XResolution`, `YResolution` and `ResolutionUnit` are accepted
only in their narrow non-transforming forms. `Predictor` is accepted only in
the compression combinations above. The byte payloads of `Photoshop` and
`ImageSourceData` (`Adobe Photoshop Document Data Block`) are accepted as
inert metadata with their exact BYTE and UNDEFINED TIFF types; their counts,
offsets and ranges are checked, but their contents are neither interpreted nor
reported. All other tags or compression, palette colour, planar samples,
alpha, non-8-bit samples, additional IFDs, duplicate metadata, inconsistent
counts, invalid LZW codes or expansion, overlapping ranges and trailing sample
bytes fail closed. At most four zero bytes of terminal file padding are inert;
non-zero or longer unreferenced trailing data fails closed.

Every logical RGB or component byte is compared in memory and the inclusive
peak-error limit decides the result. Worker output is exactly
`components,width,height,samples,peak,limit,passed`; the outer report adds only
the locked pack and case identities, the selected JPH `b_magb`, and the
declared `m_magb` with final passed, failed, blocked and not-applicable
counts. Paths, input or
reference hashes, pixel values and derived images are never reported or
persisted. Case IDs must also match the catalogue's report-safe lowercase ASCII
path-token grammar before they can be printed. Ordinary Rust and Python tests
use only project-authored synthetic JP2, JPH, TIFF and PGM bytes and do not
open a materialised corpus.

### Component coding-style overrides

The main-header COC parser and its project-authored synthetic fixtures follow
ISO/IEC 15444-1:2024, Annex A, A.6.1 and A.6.2, including Tables A.15 and
A.18–A.23, PDF pages 46–51. COD supplies the default coding style and COC
replaces the component-local fields for its named component. Components with
no override retain the COD fields. The canonical transcription consulted for
this implementation was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose and
fixtures are project-authored and do not reproduce ISO expression.

The parser rejects malformed lengths, duplicate or out-of-range component
selectors, reserved forms, and tile-part COD or COC precedence that it cannot
resolve unambiguously. It retains structurally valid explicit precincts and the
HT coding-method bit so metadata inspection can report them independently of
native decode admission. Decoder classification, packet parsing, code-block
reconstruction, quantisation, and synthesis all consume the same resolved
style and continue to reject combinations outside their supported profiles.

HT COC coding-method signalling follows ISO/IEC 15444-15:2019, Annex A, A.3.2
and A.4, including Tables A.3–A.4, PDF pages 36–38. Bit 6 identifies an
HT-capable tile-component; bit 7 in combination with bit 6 admits mixed classic
and HT code-blocks. The parser retains both forms. The retired native HT
decoder admitted only the homogeneous HT form without additional style flags;
the general Part 1 path, which now decodes every HT code-block, admits both.
The canonical transcription consulted for this boundary was retrieval revision
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`.

Part 15 signalling tests independently retain CPF values that identify a
corresponding Part 1 profile, distinguish initial placeholder passes from the
first HT set, and reject later zero-length as well as non-empty sets under a
SINGLEHT declaration. HTMIX is not passed through the homogeneous HT packet
validator; the general Part 1 path discovers each mixed code-block's method
instead ([HTMIX decoding](htmix-decoding.md)).

### Profile-0 component quantization overrides

The native component multi-tile decoder resolves a main-header QCC over the
main QCD only for the component selected by QCC. Components without an
override retain the QCD default. The resolver derives the selector width from
the SIZ component count and applies the same checked quantization-style,
guard-bit and step-size parsing to QCD and QCC. Selective decode validates
wavelet compatibility after QCC precedence for each requested component;
unrequested defaults are still parsed structurally but do not widen the
selected-component contract.

This behaviour follows ISO/IEC 15444-1:2024, Annex A, A.5.1 and A.6.4–A.6.5,
including Tables A.9 and A.28–A.31, and Annex A, A.10, including Table A.45,
PDF pages 41–42, 52–54 and 63–64. The canonical transcription consulted for
this implementation was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose and
fixtures are project-authored and do not reproduce ISO expression.

Synthetic regressions cover QCC before QCD, QCD fallback for unmentioned
components, effective selected-component compatibility, the one-byte/two-byte
selector boundary, end-to-end native multi-tile decode, and fail-closed
handling of truncated, duplicate, out-of-range, reserved or
transform-incompatible forms. Tile-header QCC precedence and encoder-side QCC
production remain outside this decoder increment.

### Bounded Profile-0 progression override

The native component decoder accepts one main-header POC record when its
effective intersection with the codestream covers every component, resolution
and quality layer in LRCP order. Legal component and resolution end values may
extend beyond the actual codestream domain; the decoder intersects those ends
with the SIZ and COD domains. The POC order replaces COD progression for packet
walking without changing COD's layer or decomposition counts.

This behaviour follows ISO/IEC 15444-1:2024, Annex A, A.6.6 including Figure
A.15 and Table A.32, and Annex B, B.12–B.12.3 including Figures B.14–B.15,
PDF pages 54–55 and 96–99. The canonical transcription consulted for this
implementation was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose and
fixtures are project-authored and do not reproduce ISO expression.

Synthetic regressions cover COD override, broad legal end bounds, successful
native multi-tile reconstruction, inline SOP/EPH combinations, malformed
lengths, duplicate markers, multiple or partial volumes, reserved orders and
tile-header precedence. Multiple progression volumes, other POC orders,
tile-part POC precedence and encoder-side POC production remain outside this
decoder increment.

### Profile-0 P0.07 tile-part progression schedule

The general Part 1 path serves the P0.07 window: component zero of the
upper-left 128-by-128 tile of the locked 256-tile, signed 12-bit reversible
shape with eight COD layers, SOP/EPH, one PLT segment per tile part, and two
tile-header POC records for tile zero. The first tile part contributes the 72
LRCP packets for resolutions zero through two. Tile zero's final tile part
contributes the remaining 24 LRCP packets for resolution three. Packet-header
state and SOP numbering continue across that tile-part boundary. The retired
route `part1-p0-07-progression-change` admitted only this shape and window
([retired routes](#retired-routes)); other regions, components, layer limits
and reductions were already served by the general path.

The POC syntax, precedence and packet-volume rules follow ISO/IEC
15444-1:2024, Annex A, A.6.6 and Annex B, B.12–B.12.3, PDF pages 54–55 and
96–99. The canonical transcription consulted was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. ISO/IEC 15444-4:2024, Annex C,
C.2.1.1 and Table C.1, PDF page 31, supplies the scalar P0.07 component,
window, precision and error limits; its consulted transcription was retrieval
revision `725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`. Project-owned packet-order
regressions and a synthetic fixture of the same structure exercise the 72+24
boundary without embedding protected conformance bytes.

### Profile-0 P0.08 heterogeneous reversible component

The general Part 1 path serves P0.08 component zero at reduction five. The
point has one origin-aligned 513-by-3072 tile with three signed 12-bit
unit-sampled components, three COC assignments, QCC overrides for components
zero and two, thirty-layer CPRL reversible coding, default precincts, and
SOP/EPH packet markers. The effective component resolution counts are seven,
eight and nine, forming one 720-packet CPRL sequence. The request returns the
full reduced component zero as planar signed 12-bit output at 17 by 96; the
comparison runner applies the existing signed arithmetic conversion to the
signed 8-bit oracle. The retired route `part1-p0-08-heterogeneous-reversible`
admitted only this shape and request ([retired routes](#retired-routes)).

The coding-style and component-override rules follow ISO/IEC 15444-1:2024,
Annex A, A.6.1–A.6.2 and Tables A.13–A.20, and the packet progression rules in
Annex B. The canonical transcription consulted was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. ISO/IEC 15444-4:2024, Annex C,
C.2.1 and Table C.1, PDF page 31, supplies the component-zero reduction-five
geometry and error limits; its consulted transcription was retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`. Project-owned regressions cover
the 720-packet CPRL order and the request on a synthetic fixture of the same
marker structure with non-zero samples, without embedding protected
conformance bytes.

Other whole-image reductions of P0.08, and its other components, are served by
the general path too; the Class 1 comparison of its three components at a
one-level reduction uses it.

### Profile-0 P0.10 subsampled reversible MCT component

P0.10 has a full-resolution component-zero admission, whose request the domain
adapter, route `general-part1-domain-adapter`, serves on the general Part 1
path. It admits one exact 256-by-256 reference grid split into four 128-by-128
tiles, with three unsigned 8-bit components sampled 4 by 4. The main header
contains only the exact COD and QCD defaults: two-layer LRCP, reversible 5/3,
three decompositions, MCT signalling, default precincts and no inline packet
markers. Nine empty-header tile parts form dense logical payloads for the four
tiles, and each logical tile contains exactly 24 packets. The public output is
only the transformed component-zero plane before inverse RCT, described on its
native 64-by-64 component grid. Rendered output, other component selections,
quality-layer limits, regions, reductions, tile selection, marker overrides and
other tile-part topologies remain excluded.

The component sampling, MCT and coding-style rules follow ISO/IEC
15444-1:2024, Annex A, A.5–A.6 and Tables A.9–A.20; packet progression and
Profile-0 tile-part ordering follow Annex B and Annex C. The canonical
transcription consulted was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`. ISO/IEC 15444-4:2024, Annex C,
C.2.1 and Table C.1, PDF page 31, supplies the component-zero geometry and
error limits; its consulted transcription was retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`. Project-owned regressions cover
the exact raw coding and quantisation payloads, per-tile packet order, native
component-grid stitching and the narrow public request shape without
embedding protected conformance bytes.

### Profile-0 P0.13 high-component progression and ROI component

P0.13 has a full-resolution component-zero admission, whose request the domain
adapter, route `general-part1-domain-adapter`, serves on the general Part 1
path. It admits one exact 1-by-1 raw codestream with 257 unsigned 8-bit
unit-sampled components, thereby requiring the two-byte component-selector
forms of COC, QCC, RGN and POC. The main header contains the exact
component-two coding-style override, component-one and component-two
quantisation overrides, component-three Maxshift assignment, and two POC
records. Those records cover components 0–127 in one RLCP volume and components
128–256 in one CPRL volume, for 514 single-precinct packets. The public output
is only transformed component zero before inverse RCT. Rendered output, other
components, reductions, regions, tiles, quality-layer limits, altered marker
placement and wider progression or ROI forms remain excluded.

The two-byte selector boundary and marker fields follow ISO/IEC
15444-1:2024, Annex A, A.5–A.6 and Tables A.9–A.32; POC precedence and packet
progression follow Annex B. The canonical transcription consulted was
retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977`. ISO/IEC
15444-4:2024, Annex C, C.2.1 and Table C.1, PDF page 31, supplies the exact
component-zero 1-by-1 output contract; its consulted transcription was
retrieval revision `725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7`.
Project-owned regressions cover exact two-byte marker payloads, the 514-packet
two-volume order and the narrow public request shape without embedding
protected conformance bytes.

### Native multi-tile spatial component decode

The public partial API admits one origin-aligned raw Part 1 shape for spatial
decode across tiles: one unsigned 8-bit unit-sampled component, reversible 5/3
coding with exactly two decompositions, one LRCP quality layer, default
precincts and one complete tile part per SIZ tile. A tile part may carry a PLT
series between its SOT and SOD. The series must span the tile-part payload, and
the packet walker checks each length against the packet boundary it parses.
Output remains planar at full resolution. A non-empty image-relative region may
intersect any number of tiles, while `TileSelection` resolves to exactly one
checked SIZ tile rectangle clipped to the image. Region and tile selection are
mutually exclusive; `All` and component zero, full and zero-discard resolution,
and unlimited and one-layer requests are equivalent within this one-component,
one-layer shape.

Prepared planning retains only intersecting tile payloads and assembles their
cropped output directly into caller rows. Synthetic 3-by-3-tile regressions
cover one-, two- and four-tile regions, clipped edge and corner tiles,
partition-and-stitch equivalence, positioned sources, caller padding,
selective-work counters and both bounded-window and full-tile synthesis copy
paths. The same profile admits non-zero image and tile origins only when both
origin pairs and both nominal tile extents are multiples of four. This keeps
every clipped tile-component start on the current two-level local synthesis
phase. Public requests remain image-relative while component descriptors
retain their absolute native origins.

The project-authored non-zero-origin fixture encoder writes coherent SIZ
geometry and derives clipped packet and absolute code-block topology before
encoding. Its odd 131-by-99 image uses distinct image and tile origins, clipped
first and final tiles, and exercises the same slice and positioned-source
routes. `crates/emuella-j2k-test-support/tests/multitile_plt.rs` encodes the
zero-origin profile with the project's own multi-tile encoder. It derives each
tile's packet lengths from the parsed code-block ranges and inserts one PLT
segment per tile-part. Regions, tile selection, discovery, and slice and
positioned-source preparation must then give the same samples with and without
PLT. PLT lengths that stop short of the payload, or that sum to it but split
packets elsewhere, are refused. Unaligned origins or extents, tile origins
beyond the image origin, reduction, signed or higher-precision samples,
subsampling, MCT, irreversible 9/7, extra layers, progression changes, coding
or quantisation overrides, ROI, packet relocation, inline markers, fragmented
tile parts and interleaved output remain fail closed at this boundary.

The checked image, tile and component geometry follows ISO/IEC 15444-1:2024,
Annex A, A.5.1 and Annex B, B.1–B.5, PDF pages 41–44 and 79–85. Coding-style
and tile-part structure follow Annex A, A.6 and A.4.2, and packet progression
follows Annex B. The canonical transcription consulted was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). Tests use only the
project-authored multi-tile encoder fixture.

### Classic reversible-MCT regional component decode

A deterministic project-authored 256-by-192 fixture exercises the exact
source-backed classic profile without retaining external codestream bytes or
derived pixels. It carries five reversible 5/3 levels, 19 LRCP layers, default
precincts, inline EPH, one TLM entry, a 342-packet PLT series and reversible
MCT with code-block style zero. First inclusion varies across layers zero
through six; each non-empty block then contributes two further positive-byte,
positive-pass fragments, with activity varying by component and resolution and
reaching layer eighteen. Structural tests parse the actual packet ranges,
reconcile them with PLT, and require continuation in every component/resolution
pair, staggered inclusion, differing activity and retained empty packets.

The fixture retains each block's single continuous MQ codeword. Test-only
Tier-1 accounting observes every input byte needed by each completed pass,
including lookahead, and excludes endpoints that used synthetic input. Chosen
prefixes include a following byte when needed to avoid a trailing `0xff`.
Before packetisation, each prefix must decode identically to the same declared
pass count from the full codeword. These are conservative fixture boundaries,
not a rate-allocation algorithm or new application encode profile. The packet
constraints and MQ termination basis are ISO/IEC 15444-1:2024, B.10.7,
B.10.7.1 and D.4–D.4.3 (physical pages 93, 124–125; reviewed retrieval
`34e5d1639b9f121807e620c001893ca9d2c8f977`). D.4.3 supplies informative
truncation guidance; the sufficient-prefix choice is project-authored.

The authored RGB sample formula is the oracle. Equivalent `TNsot=0` and
`TNsot=1` forms decode all three full planes and one selected component across
non-trivial code-block-boundary and image-edge regions.

Planning regressions prove that one requested component retains the same three
transform dependencies as an all-component request, while regional packet
body reads, code-block work and Tier-1 bytes remain below full-image work.
Positioned-source metrics prove bounded reads rather than full materialisation;
padded output and an execution-time callback failure prove caller-buffer
atomicity. The C ABI regression requests one component, observes one published
plane with the requested source-component descriptor, and checks exact pixels.
Full-region resource tests derive the aggregate admitted dependency, transform
and requested-RGB staging bytes from a successful run, then prove that a limit
one byte below that requirement fails before any source read or caller
mutation. They also require non-zero allocation telemetry and fail-closed
handling of forced synthesis backend and crossover options.

Malformed variants cover an out-of-range tile, non-zero first `TPsot`, a
non-one declared count, TLM and `Psot` disagreement, duplicate indices,
inconsistent declarations, a well-formed but unsupported second part, a missing
part and truncation. Existing sequence validation remains the authority; the
profile-local `TNsot=0` permission is applied only after the complete parse.
Independent opt-in Layer 2 evidence and its limits are recorded in the
[MCT layer-continuation qualification](mct-layer-continuation-qualification.md).

### Native quality-layer truncation

The public component APIs admit leading-quality-layer selection for one narrow
raw Part 1 profile: an origin-aligned single tile with one unsigned 8-bit,
unit-sampled grayscale component, reversible 5/3 coding with exactly two
decompositions, default precincts, coding-pass termination, LRCP progression,
exactly two declared layers and one complete tile part. Coding-pass termination
provides a standards-valid independently decodable boundary for the layer-one
pass prefix; an unterminated style-zero MQ prefix is not treated as a byte
boundary. Output is the complete image in one planar component. `None`,
`Some(2)` and limits above two produce the complete decode; `Some(1)`
reconstructs only the first contribution and `Some(0)` is invalid.

This two-layer gate is additive to the existing one-layer component profiles.
Their previously admitted spatial, reduced, subsampled, caller-owned and
positioned-source routes continue to treat every positive layer limit as the
complete one-layer output.

The feature-gated project-authored fixture retains the production Tier-1
terminated-segment boundaries. It places a non-empty set of complete pass
segments in layer one and the remaining segments in layer two, while carrying
inclusion, missing-MSB tag-tree and Lblock state through genuine layer-major
packet headers. A separate one-layer codestream is written from exactly the
prefix pass set and serves as an independently parsed pixel oracle. A Tier-1
property matrix separately re-encodes each proposed pass prefix and requires
its bytes and decoded coefficients to match the same leading segments of the
complete emitted codeword. Tests require the limited two-layer decode to equal
that oracle exactly and to differ deliberately from the complete two-layer
image.

Prepared slice and positioned-source tests visit the same packet-header count
for limited and complete requests, while proving non-zero excluded layer-two
body bytes and lower retained Tier-1 byte and coefficient-position work for
the limited request. Positioned-source accounting also proves that excluded
body bytes are not physically read. Malformed later packet headers still fail
closed because every header is parsed; corrupt later bodies may be skipped,
whereas selected-body corruption is rejected before a directly staged public
caller buffer is published. Prepared execution retains its documented
non-transactional boundary after entropy work begins.

Regions, tile selection, every reduction form, non-zero origins, multiple,
subsampled, signed or higher-precision components, MCT, irreversible 9/7,
HT block coding, containers, non-LRCP progression, coding or quantisation
overrides, explicit precincts, inline markers, extra mechanisms and fragmented
tile parts remain excluded from this profile. These exclusions are exercised
through owned, information, retained-plan and positioned-source admission
routes without widening the separate multi-tile spatial predicate.

## Bounded-route equivalence

This section records, for each bounded decode route that the general Part 1
path or the general presentation could replace, whether the general path
returns exactly what the route returns. Comparisons are made in the route's
own component domain. A route whose request asks for an image-domain
component but receives codestream component zero, before the inverse
component transform (CS0 below), is compared with the general path's
codestream domain. Evidence comes from two sources:

- Synthetic parity: `crates/emuella-j2k-core/src/route_parity_tests.rs`
  reaches each route on project-authored fixtures and compares samples,
  `ImageInfo`, component descriptors, the shape or partial description, the
  component descriptor query, caller-owned output and one neighbouring
  request. Where the two paths differ, the test asserts the exact difference.
- Corpus equivalence: every Part 4 point that one of these routes serves,
  decoded by default and with `--general-only` (see the
  [decoded-pixel canary](#decoded-pixel-canary)). The runs used codec
  `7f223d02a62e7766a3fdaa744c3d0e96bc8a5b83`, catalogue `58011c9`, suite
  revision 25 and pack `jpeg-2000/conformance@15444-4-2024-ed4`. They covered
  the J2K Class 0 Profile 0 canary, DS0 Classes 0 and 1, and the rendered
  comparison. Both modes pass every record. The runners compare Class 0
  P0.10 and P0.13 in the codestream domain, a request that the general path
  serves directly, so no runner record reached the classic P0.10 and P0.13
  routes, which answered only an image-domain request for component zero.
  Their corpus evidence comes from a separate comparison of the same two
  points with component zero requested in the image domain, which those
  routes served, against the general path's codestream-domain decode.

"Bit-identical" means that the two decoded images agree in every sample, in
`ImageInfo` and in every component descriptor. A local diagnostic build of
the comparison worker, not part of this repository, wrote each decoded image
for that check. Resource figures come from a release build of the same
revision, run five times per path on one host. They are the median wall time
and the largest peak resident set size of the whole worker process, which
also reads the reference and compares. The general path is accepted when it
needs no more than 1 s and 256 MiB per point, or twice the bounded route's
figures if those are larger. These figures support retiring routes that serve
only fixed conformance points. They are not throughput evidence for the
production decode routes.

### Equivalence by route

"CS0 adapter" marks an image-domain request that the route answers with CS0.
The general path gives the same samples when the request is made in the
codestream domain, so a thin adapter that keeps the route's admission and
asks the general path for the codestream domain preserves the output. That
adapter is the domain adapter, route `general-part1-domain-adapter`: a kept
admission predicate sends the request to the general path with
`before_component_transform` set.

| Route | Part 4 points | Equality with the general path | Resources | Difference |
|---|---|---|---|---|
| R1 `jp2-presentation` (retired) | none | synthetic: equal to the general presentation, including the out-of-table palette refusal | no point | none |
| R2 `jp2-high-precision-greyscale` (retired) | none | synthetic: equal to the general presentation | no point | none |
| R3 `jp2-sycc-420` (retired) | Annex G JP2 file 3 | synthetic and corpus: equal; corpus bit-identical | within | none |
| R5 `ht-high-component` (retired) | DS0 C0 P0.13, through R16 | synthetic and corpus: equal in the codestream domain; corpus bit-identical | within | CS0 adapter; the route refused `decode_component_info`, which the general path serves, and the adapter keeps that refusal |
| R6 `ht-native-component-grid` (retired) | DS0 C0 P0.02; DS0 C1 P0.02 component 0; DS0 C0 P0.10, through R16 | synthetic and corpus: equal in the codestream domain; corpus bit-identical | within | CS0 adapter |
| R9 `part1-p0-13-high-component-progression` (retired) | C0 P0.13, image-domain request | synthetic and corpus: equal in the codestream domain; corpus bit-identical | within | CS0 adapter; the route refused `decode_component_info`, and the adapter keeps that refusal |
| R10 `part1-p0-10-subsampled-reversible-mct` (retired) | C0 P0.10, image-domain request | samples and component descriptors equal in the codestream domain | within | `ImageInfo` and the shape describe the 64×64 native plane, where the general path describes the 256×256 reference grid, and a shape adapter keeps that description. CS0 adapter; the route refused `decode_component_info`, and the adapter keeps that refusal |
| R13 `ht-roi-window` (retired) | DS0 C0 P0.03, P0.07, P0.15 | synthetic and corpus: equal; corpus bit-identical | within | none |
| R15 `ht-reduced-*` (six branches, retired) | DS0 C0 P0.04, P0.05, P0.06, P0.08, P0.09, P0.14 | synthetic and corpus: equal, except P0.06; corpus bit-identical except P0.06 | within | P0.06 ROI reconstruction (below); the six-level and two-level MCT branches are served by the domain adapter |
| R16 `ht-codestream-component-zero` (retired) | DS0 C0 P0.10 (R6 underneath), P0.13 (R5 underneath) | synthetic and corpus: equal; corpus bit-identical | within | none beyond R5 and R6 |
| R17 `part1-p0-08-heterogeneous-reversible` (retired) | C0 P0.08 | synthetic and corpus: equal; corpus bit-identical, peak 5 and MSE 2.6078 on both paths | within | none |
| R18 `part1-p0-07-progression-change` (retired) | C0 P0.07 | synthetic and corpus: equal; corpus bit-identical | within | none |
| R19 `part1-reduced-*` (four branches, retired) | C0 P0.04, P0.05, P0.06, P0.14 | synthetic and corpus: equal, except P0.06; corpus bit-identical except P0.06 | within | P0.06 ROI reconstruction (below); the P0.14 and P0.04 branches are served by the domain adapter |
| R21 `part1-multitile-region` (retired) | none | synthetic, through the route function: equal samples and `ImageInfo` | no point | the component descriptor's `x_origin` was 0 where the general path gives 2. The public dispatch never reached the route, so its fixture's public answer, the general path's, is unchanged |
| R22 `compatibility-crop` (retired) | none | synthetic: equal samples and `ImageInfo`; equal descriptors on classic Part 1 | no point | on HTJ2K and JPH input the crop's descriptors carried no `source_component`, and `decode_partial_component_info` refused while the decode succeeded; the owner accepted the general path's descriptors |

On C0 P0.04 to P0.08 and P0.14, the canary's caller-owned run requires the
`decode_partial_into` output to equal the routed decode, and it does. The
caller-owned writes therefore agree with the general path wherever the samples
do, which is every one of those points except P0.06.

### Prepared Part 1 family

`crates/emuella-j2k-core/src/prepared_family_parity_tests.rs` compares the
prepared Part 1 family with the general path on project-authored fixtures:
R20 `part1-selective` and the facade's partial items around it, R12 the direct
planar whole-image write behind `decode_into` and `decode_component_info`,
R23 the prepared items `prepare_part1_decode`,
`prepare_part1_decode_from_source`, `Part1SourceIndex::prepare` and
`execute_prepared_part1_decode`, and R4 the rendered sYCC partial.
`decoder_regions_equal_the_general_path` in the C ABI crate compares the plain
and indexed C ABI decoders, which execute R23, with `SourceDecoder`. The
general path is `SourceDecoder` with kept plans for R20 and R23, the general
direct caller-owned write for R12, and a window of the general presentation
for R4. The fixtures include the structure of Part 4 point P0.09 with
synthetic samples, the rendered sYCC fixtures, multi-tile, damaged
multi-tile, subsampled, offset, layered and reversible-MCT inputs, and the
requests include whole-image, region, tile, reduced, layer-limited and
window-sequence requests. Caller-owned output is written into padded storage
filled with a sentinel: the padding must still hold it after every write,
and a failed write must leave the whole storage holding it. Each test
asserts every difference exactly.

The family now decodes on the general path, so each route serves every
request the general path serves, with equal samples, caller-owned output and
work counters, with and without the `parallel` feature (#243). Its earlier
refusals of requests the general path serves are gone (decision 10, additive
success, with decisions 12 and 13 for layer-limited reversible-MCT and
damaged multi-tile requests; see
[retired bounded routes](decoding-profiles.md#retired-bounded-routes)).

| Route | Samples | Difference | Cover |
|---|---|---|---|
| R20 | equal | a one-component region of the native multi-tile greyscale profile is described as `Grayscale`, where the general path gives `Unknown` | decision 19 (Q6) |
| R12 | equal | none | none needed |
| R23 | equal | the Q6 description through `prepare_part1_decode`; the source-backed items describe colour model `Unknown` on exactly the 18 fixtures the test names, where the general path gives `Grayscale` or `RGB` | decision 19 (Q5 and Q6) |
| C ABI decoder | equal | none; the C ABI publishes no colour model | none needed |
| R4 | equal on all 384 window and layout cases | R4 refused reduced windows and windows of an irreversible file, which are now those of the whole image rendered in the same way; the codestream domain is still refused, since it has no rendered form | decision 10 |

Every window is now rendered from the general Part 1 path and the general
presentation's sample and hold and sYCC conversion, and R4's admission is gone
([parts of an image](jp2-presentation.md#parts-of-an-image)). The windows
compared include every window of two 5 by 3 files, so chroma at every odd and
even window edge is compared.

The realistic-input probe reads the RarePlanes streams and P0.09 from the
local approved artefact store into memory, writes nothing and prints one JSON
line per input and endpoint with the input's path, SHA-256 digest or size,
dimensions, request counts and verdict:

```sh
EMUELLA_PREPARED_FAMILY_PROBE_ROOT=<emuella-testdata>/artifacts \
  cargo test --release -p emuella-j2k-core --lib \
  prepared_family_parity_tests::realistic_input_bit_identity_probe -- --ignored --nocapture
EMUELLA_PREPARED_FAMILY_PROBE_ROOT=<emuella-testdata>/artifacts \
  cargo test --release -p emuella-j2k-capi --lib \
  tests::realistic_input_decoder_probe -- --ignored --nocapture
```

Each endpoint serves up to 15 requests per input: the whole image, an
interior, an edge and a one-sample window, a one-component window, reduced
whole and windowed requests, a layer-limited window and the six windows of a
3 by 2 grid. R12 serves whole-image, one-component and layer-limited
requests. The source-backed R23 items' `Unknown` colour model, which the
parity tests record, is not repeated in the probe's differences. On the revision
that adds these tests to codec `b1717295caea13275161e3cba1e44182b28fea73`,
in a release build with default features, every served answer's
samples and component descriptors equal the general path's, and so does its
`ImageInfo`, apart from that held colour model of the source-backed R23 items
and the C ABI decoders.
The same holds with the `parallel` feature, where work counters are not
compared. Each run took under 6 minutes with a peak resident set under
600 MiB.

| Inputs | R20 | R12 | R23, each item | C ABI decoders |
|---|---|---|---|---|
| RarePlanes `94_104001000B823500` MS16, styles 0 and 1 (1213×688, 8 components, 16-bit) | 14 bit-identical | not served | 15 bit-identical | 15 bit-identical |
| PAN16, styles 0 and 1 (4851×2752, 1 component, 16-bit) | 14 bit-identical | 3 bit-identical | 15 bit-identical | 15 bit-identical |
| RGB16, styles 0 and 1 (1213×688, 3 components, reversible MCT) | 10 bit-identical | 2 bit-identical; layer-limited refused | 11 bit-identical; reduced and layer-limited declined | 11 bit-identical; reduced and layer-limited declined |
| RGB8, styles 0 and 1 (4851×2752), and `105_104001002F92BB00` RGB8, styles 0 and 1 (10651×1581) | 10 bit-identical | 2 bit-identical; layer-limited refused | 11 bit-identical; reduced and layer-limited declined | 11 bit-identical; reduced and layer-limited declined |
| Part 4 P0.09 (17×37) | 14 bit-identical | 3 bit-identical | 15 bit-identical | 15 bit-identical |

Every refusal or decline is of a request that the general path serves, so
replacing the route is additive success under decision 10; the reversible-MCT
layer-limited refusals are those of decision 12. R23's work counters show the
route windowing a tile-component that the general path synthesises whole on
10 of the 15 requests of each MS16 and PAN16 input and 8 of the 11 served
requests of each RGB input, and on no request of P0.09; their settlement is
left to increment 3 and #243.

#### Images above 64 Mi samples

`crates/emuella-j2k-core/src/large_image_tests.rs` holds the family to the
answers of codec `a143253adea3cbac5701ebf19d5095ad355ee4c2`, the last revision
that decoded it on the retired engine, for images whose components hold more
than 64 Mi samples. Every image is authored here and repeats the tiles or
precincts of a 256 by 256 image, so that its coded form stays small. The
recorded answers cover windows near and far from the origin, reduced windows,
single components and whole tiles, through `decode_partial`,
`decode_partial_into` and the three prepared items. A digest the revision
returned is returned again. Where it refused (cases (a) to (e) of the
[compatibility notes](decoding-profiles.md#retired-bounded-routes)), the
samples equal a window that it served of a smaller image with the same
repeats, the repeated tiles of such an image, or the samples that were coded.
One test makes the requests of a viewer on a tiled 11-bit image, a 32 by 32
region, the same again, a region around it and its whole tile, and bounds the
retained workspace to 8 MiB and the source bytes to those the revision read
for the whole tile. The C ABI crate compares the plain and indexed decoders
with the general path on two such images.

In the codestream crate, `thin_windows_of_large_tiles_hold_storage_in_proportion`
decodes windows of one row and one column on tiles above 256 Mi samples whose
code-blocks lie across them, bounds the samples each component holds by the
window's, and shows that more components hold no more at once.
`window_storage_admits_every_reversible_window` compares the storage bound
with the windows the retired engine could serve. In the core crate,
`source_windows_of_tiles_of_many_components_are_served` prepares windows of
one tile of 8 and of 200 components, far above 256 Mi samples in all, from a
source.

Four tests are ignored in the ordinary run because they need a release
build: the success and refusal matrix at 64 Mi and 256 Mi samples on every
entry point, which decodes every admitted request, one that decodes a whole
component of 80 Mi samples through every item, and two that encode images of
71 Mi samples and more.

```sh
cargo test --release -p emuella-j2k-core --lib large_image_tests \
  -- --ignored --nocapture --test-threads=1
```

### Owned baseline route

R11 `owned-baseline` is retired, and the general Part 1 path serves every
request it served, including its layer-limited form and the region-selected
form that `decode_partial` reported as `part1-selective`.
`crates/emuella-j2k-core/src/owned_baseline_parity_tests.rs` holds the digests
of R11's answers, recorded from the owned engine before its removal, and
requires the general path to reproduce them. The fixtures reach each of the 17
profiles R11 admitted: the repository's encodes of 8, 14 and 16-bit, one to
four-component, subsampled, multi-tile, offset-origin, precinct, irreversible
and JP2 inputs, the structure of Part 4 point P0.09 with synthetic samples, and
the prepared-family fixtures. The digests cover samples, `ImageInfo` and
component descriptors for rendered, whole-image, identity, one, two and
repeated components, layer-limited and all-layers requests, in planar and
interleaved layouts, and for the partial forms. Further tests require:

- `decode_shape`, `decode_component_info`, `decode_into` and
  `decode_into_with_workspace`, with one workspace kept across every input, to
  agree with `decode`, and the partial endpoints with `decode_partial`, with
  caller-owned writes into padded storage that keep the padding;
- the work counters that the owned engine reported for component selections;
- images with an odd origin to decode in every full request form;
- headers that contradict Part 1 without changing the decode, which R11
  accepted, to keep decoding; and
- each plane of a sampled 9/7 image to hold its descriptor's samples, within
  2 of the coded ones. R11 returned wrong planes there.

`large_image_tests::owned_baseline_requests_above_64_mi_samples_keep_their_answers`
covers images above 64 Mi samples in every request form R11 served.
[Retired bounded routes](decoding-profiles.md#retired-bounded-routes) lists
every changed outcome.

Before the deletion, one read-only program, built at the base revision and with
the change, wrote a digest of every answer of `decode`, `decode_shape`,
`decode_component_info`, `decode_into`, `decode_into_with_workspace`,
`decode_partial`, its descriptions and its caller-owned forms on three sets of
inputs, in memory and in a release build:

- The parity fixtures and the Part 4 profile 0 and 1 codestreams, and, from the
  local approved store, the RarePlanes streams below, the
  `106_10400100413CDF00` streams in both styles, and the two generated
  8500×8300 16-bit streams above 64 Mi samples, one with 1024-sample tiles and
  one with 1024-sample precincts. Every request that the base served returns
  the same samples, `ImageInfo`, descriptors and caller-owned writes,
  including the interleaved windows of the precinct stream that the base still
  served through R11.
- 77,272 copies of 61 fixtures, raw and in JP2, with changed header and packet
  bytes.
- 8,485 authored codestreams with random valid parameters.

On the last two sets no request that the base served is refused, and samples
differ only in the sampled 9/7 planes above: on 250 random streams and 13
changed copies, where the base's own `decode_partial` of the whole image
returns the new samples of each random stream.

The base's whole decodes of the realistic and Part 4 inputs that R11 served:

| Inputs | Requests R11 served, each planar and interleaved | `decode` and `decode_into` |
|---|---|---|
| RarePlanes `94_104001000B823500` MS16, styles 0 and 1 (1213×688, 8 components, 16-bit) | whole image, one component, layer-limited | 6 bit-identical |
| PAN16, styles 0 and 1 (4851×2752, 1 component, 16-bit) | whole image, one component, layer-limited | 6 bit-identical |
| RGB16, styles 0 and 1 (1213×688, 3 components), RGB8, styles 0 and 1 (4851×2752), and `105_104001002F92BB00` RGB8, styles 0 and 1 (10651×1581) | whole image | 2 bit-identical |
| Part 4 P0.01 (128×128), P0.09 (17×37) and P0.11 (128×1) | rendered, whole image, one component, layer-limited | 8 bit-identical |
| Part 4 P0.12 (3×5) | whole image, one component, layer-limited | 6 bit-identical |
| Part 4 P0.14 (49×49, 3 components) | rendered, whole image | 4 bit-identical |
| Part 4 P0.16 (128×128) | rendered, whole image, one component | 6 bit-identical |
| Part 4 P0.02 (127×126) | whole image and one component, planar only | 2 bit-identical; the diagnostic work counters equal the general path's |

R11 admitted no other Part 4 profile 0 or profile 1 codestream.

### General-path HT cleanup kernel

The general path decodes HT cleanup passes with the native cleanup kernel that
the retired R7, R8 and R14 used, where its result is certainly that of the
project-authored cleanup pass in `emuella-j2k-ht`'s `code_block.rs`, which
decodes every other set (see `general-part1-decode.md`). Its tests prove the
coefficients and refusals unchanged:

- `code_block.rs` compares the two passes, with the kernel's own MagSgn
  reader and each prepared backend the machine runs, on conforming segments
  from the crate encoder in whole-octet and odd shapes at every `S_blk`, and
  on damaged copies: changed bits and bytes, MagSgn stuffing violations,
  removed and added bytes, changed `Scup` and random bytes. A child process
  repeats the comparison under `EMUELLA_J2K_HT_BACKEND=scalar` and
  `reference`. Targeted tests refuse magnitudes past the coefficient store,
  stuffing violations and MagSgn reads past the prefix as the
  project-authored pass does, and an exhaustive test checks that the
  kernel's 7-bit VLC lookup finds the codeword of that pass's bitwise
  search in every context of both tables.
- In `emuella-j2k-codestream` tests, every HT set the general path decodes
  is decoded a second time by the project-authored pass alone, and any
  difference in output or refusal fails the test.
- `ht_cleanup_identity_tests.rs` in `emuella-j2k-core` decodes every HT
  route-parity fixture through the general path under the same audit.
- The `general_encode_round_trip` fuzz target of the codestream fuzz workspace
  encodes an image, coding, markers, thread count and limits of its input's
  choosing with the [general encoder](general-encode.md#testing), on one thread
  and on several, decodes the result, and decodes a damaged copy of it.
  A separate mode selects a single tile with standard wavelets and checks
  complete streams and working limits across panel boundaries.
  The workspace tests run the `general_encode_allocations` example of
  `emuella-j2k-test-support` to meter peak live allocations against the
  encoder's working limits, including tall tiles at the production grain.
- The `file_write_round_trip` fuzz target of the codestream fuzz workspace
  writes JP2 and JPH files with every box that the
  [file writer](file-writing.md#evidence) offers, compares them with a second
  account of the boxes and reads them back.
- The `mj2_read` fuzz target of the codestream fuzz workspace reads arbitrary
  bytes as a [Motion JPEG 2000](motion-jpeg-2000.md#evidence) file and compares
  its times and pictures with a second account of them. `mj2_write_round_trip`
  writes files of frames, audio and edits, reads them back, and reads them again
  when damaged.
- The `jpx_read` fuzz target of the codestream fuzz workspace reads arbitrary
  bytes as a [JPX](jpx.md#evidence) file, with its layers, pictures and
  presentation threads. `jpx_write_round_trip` writes files of codestreams,
  headers, compositions, extensions and metadata, reads them back, and reads them
  again when damaged.
- The `c_api_read` and `c_api_write` fuzz targets of the codestream fuzz
  workspace call the [C interface](c-abi-safety-contract.md): the first with a
  file and a source that may fail or be longer than it says, the second with
  pictures, options, Part 2 extensions and a writer of their input's choosing, and
  with the parts of a file that it reads. They cover ranges past the end of
  lists, copies that do not fit, cancellation from a callback, calls from two
  threads, and handles that outlive one another in either order. The reader
  also checks work reports, the bounds on compatible-brand copies and
  rendered channel descriptions. What is written is read again and compared.
- The `cli_picture_read` fuzz target of the codestream fuzz workspace reads
  arbitrary bytes as each format of picture that the command line takes: PNM,
  PGX, PNG and the TIFF and PGM files that its comparisons and measurements take.
  It also gives the descriptions of `info` for bytes that are a codestream or a file.
- The `cli_encode` fuzz target of the codestream fuzz workspace runs
  [`encode`](command-line.md) with the text of `--part2` for small pictures, and with
  raw codestreams that go into a JPX file or a movie, and reads back what it writes.
  It keeps its files in the system's temporary directory while it runs a command.
- Eight fuzz targets of the codestream fuzz workspace, `jpip_request` to
  `jpip_client`, cover [JPIP](jpip.md#checks) from the text of a request to a client
  and a server over connections. `jpip_server` and `jpip_client` open hundreds of
  connections a second on the loopback interface. On Linux, `unshare -rn` gives them
  a network of their own, in which `ip link set lo up` must come first, so that they
  do not take the ports of other programs. Unit tests of `emuella-jpip-http` check
  that the library reads each line that these targets start from, or refuses it as
  one that it knows.
- `scripts/check-c-api-sanitised.sh` runs the C interface's Rust tests, and its
  C and C++ consumers, with the Rust code instrumented by AddressSanitizer, or
  by ThreadSanitizer with the argument `thread`. With AddressSanitizer the
  consumers are checked by UndefinedBehaviorSanitizer too. Leaks are looked for
  in the consumers and the fuzz targets, but not in the Rust tests, whose
  fixtures last as long as the process. The [safety checks](#c-and-python-safety-checks)
  also cover the C helpers under Miri and the Python decoder under
  AddressSanitizer.
- The `ht_set_decode` fuzz target of the codestream fuzz workspace decodes
  arbitrary segments as HT sets of every code-block shape up to 64 by 64,
  every `S_blk` below 32, including the values of 18 or more where the set
  decoder uses the project-authored pass alone, zero to four coding passes,
  either causal mode and each output form, under the same audit.
- `workload_profile_answers_are_pinned` in `emuella-j2k-codestream` pins
  the HTJ2K workload profile's answers, on eight encoder streams and on every
  single-byte change and truncation of each, to those it gave before
  `trace_ht_cleanup` replaced its native trace.
- The audit, `audit_ht_cleanup` and `HtCleanupAudit`, is built only with the
  `test-support` feature of `emuella-j2k-ht`, which the codestream crate's
  tests and its `test-fixtures` feature enable, so production builds carry
  neither the hooks nor their lookup for each set.
- Cargo unifies features across a `--workspace` build, so every crate of
  such a build, a release build included, has the codestream crate's
  `test-fixtures` feature and so the audit: `emuella-j2k-test-support`, a
  workspace member, depends on that crate with the feature. A per-package
  release build, such as `cargo build --release -p emuella-j2k`, has neither.

The realistic-input probe reads the Part 4 HTJ2K profile 0 and 1
codestreams behind the DS0 and DS1 records, the JPH files, the
`hifi_ht1_02` codestream behind the Class 1HF records and the HT Vegas
candidate from the local approved artefact store into memory, decodes each
whole through the general path on one thread under the audit, writes
nothing, and prints one JSON line per input with its path, SHA-256 digest,
dimensions, the HT sets decoded, how many the native kernel decoded and the
verdict:

```sh
EMUELLA_HT_ROUTE_PROBE_ROOT=<emuella-testdata>/artifacts \
  cargo test --release -p emuella-j2k-core --lib \
  ht_cleanup_identity_tests::realistic_input_ht_cleanup_identity_probe -- --ignored --nocapture
```

On the revision that adds these tests, all 62 inputs decode identically:
56,735 HT sets, 56,709 of them by the native kernel and 26 by the
project-authored pass, with no difference in output or refusal.
On the full local Layer 2 HTJ2K journey at catalogue `58011c9`, suite
revision 25, DS0 Class 0 qualifies 18 of 18, DS0 Class 1 40 of 40, DS1
Class 0 7 of 7 and DS1 Class 1 17 of 17, and the three Class 1HF
`hifi_ht1_02` records pass, by default, with `--general-only` and with
`--max-threads 8`. Every record line, with its route, verdict, peak error
and MSE, equals that of the base revision.

### Retired routes

Retiring a route replaces its parity comparison with a regression test. Before
the route's code is deleted, the SHA-256 digests of the samples, of
`ImageInfo` and of the component descriptors that it returns on its
synthetic fixtures are recorded; the test then requires the general path to
reproduce those digests, with equal descriptions and caller-owned output. The
Part 4 points the route served are rerun on the full local Layer 2 journey.

R13 `ht-roi-window` is retired. `retired_ht_roi_window_outputs_are_reproduced`
in `route_parity_tests.rs` pins four windows: an interior window and the whole
of tile zero, on the tile-progression fixture and on the Maxshift ROI fixture.
A window that crosses the edge of tile zero, which R13 refused, was already
served by the general path and still is. On the full local Layer 2 journey at
catalogue `58011c9`, suite revision 25, every count equals that of the
retirement's base revision: J2K Class 0 Profile 0 16 of 16, Class 0 Profile 1
7 of 7, Class 1 Profile 0 35 of 35, Class 1 Profile 1 17 of 17, Class 1HF
Profile 1 J2K and HTJ2K 3 of 3 each; DS0 Class 0 18 of 18 and Class 1 40 of
40; DS1 Class 0 7 of 7 and Class 1 17 of 17; rendered 23 of 23 at the default
`M_MAGB` and 15, 22 at 12 and 16 at 11; and an unchanged inspection table,
whose three Annex H Part 2 rejections, since resolved
([Part 2 signalling](part2-signalling.md)), lie outside these claims. Every
record keeps its verdict, peak error and MSE. Only DS0 Class 0 P0.03, P0.07
and P0.15 change route, from `ht-roi-window` to `general-part1`, each at
peak/MSE 0/0. With `--caller-owned-output`, DS0 Class 0 qualifies 18 of 18,
and those three points decode into caller-owned planes equal to the owned
decode.

R15's branches other than `ht-reduced-roi` are retired. The six-level
irreversible and two-level reversible MCT branches keep their admission
predicates, and the domain adapter, route `general-part1-domain-adapter`,
serves the requests they admit on the general path with
`before_component_transform` set. The heterogeneous reversible,
scalar-derived and two-level irreversible branches equalled the general path
and are gone. `retired_ht_reduced_component_outputs_are_reproduced` and
`retired_ht_reduced_component_oracle_shapes_are_reproduced` in
`route_parity_tests.rs` pin the digests the five branches returned on their
fixtures and oracle shapes, in both requested domains for the adapter.
`inputs_just_outside_the_domain_adapter_keep_their_image_domain_answer` shows
that an input just outside each kept predicate (a component registration, a
quality-layer limit, a different decomposition count) still receives the
general path's image-domain answer. The refusal tests that the deleted R13
codestream test held for malformed markers, trailing parts and an oversized
SIZ now assert the general path's answers in `ht_window_tests.rs`. On the full
local Layer 2 journey at catalogue `58011c9`, suite revision 25, every count
again equals that of the retirement's base revision, as listed above, with an
unchanged inspection table. Every record keeps its verdict, peak error and
MSE. Only five DS0 Class 0 points change route: P0.04 and P0.14 to
`general-part1-domain-adapter`, and P0.05, P0.08 and P0.09 to
`general-part1`. With `--caller-owned-output`, DS0 Class 0 qualifies 18 of
18.

R5 `ht-high-component`, R6 `ht-native-component-grid` and R16
`ht-codestream-component-zero` are retired. R5's admission predicate and that
of R6's three-component shape are kept: the domain adapter serves the full
component-zero requests they admit, and the partial codestream-domain
requests that R16 answered with either route. R6's single-component shape has
no component transformation, so the general path serves it.
`retired_ht_high_component_outputs_are_reproduced` and
`retired_ht_native_component_grid_outputs_are_reproduced` in
`route_parity_tests.rs` pin the digests the routes returned on their
precision, layout and grid fixtures, with equal descriptions and caller-owned
output, and R16's partial answers. In `htj2k_workspace_fallback_tests.rs`,
`former_high_component_shapes_are_served_by_the_workspace_api` and
`former_native_component_grid_shapes_are_served_by_the_workspace_api` decode
every former R5 and R6 shape through `decode_htj2k_with_workspace` against
independently computed samples where the fixture provides them.
`domain_adapter_refusal_is_never_answered_in_the_image_domain` injects a
refusal into the adapter's general decode and shows that every request an
adapter predicate admits, whole-image or partial, returns that refusal
without writing caller storage, although the general path would answer the
same request in the image domain;
`domain_adapter_damaged_data_is_never_answered_in_the_image_domain` shows the
same for damaged tile data and for a selected entropy failure after packet
admission. `retired_ht_reduced_component_quantiser_mutations_keep_their_answers`
and `heterogeneous_reduced_layer_counts_keep_their_answers` pin the general
path's answers to the quantiser and layer-count mutations that the deleted
R15 codestream tests held. On the full local Layer 2 journey at catalogue
`58011c9`, suite revision 25, every count again equals that of the
retirement's base revision, as listed above, with an unchanged inspection
table. Every record keeps its verdict, peak error and MSE. Only four DS0
records change route: Class 0 P0.10 and P0.13 to
`general-part1-domain-adapter`, and Class 0 P0.02 and Class 1 P0.02
component 0 to `general-part1`. With `--caller-owned-output`, DS0 Class 0
qualifies 18 of 18.

R15's last branch, `ht-reduced-roi`, is retired, although its samples differ
from the general path's ([P0.06 ROI reconstruction](#p006-roi-reconstruction)).
`retired_ht_reduced_roi_output_differs_only_in_its_samples` in
`route_parity_tests.rs` pins the general path's output on the branch's
fixture in both component domains: its `ImageInfo` and component descriptors
have the digests the branch returned, and its samples have their own digest.
Its envelope keeps its packet permission, so inspection and packet signalling
validation still walk every packet.
`reduced_roi_public_routes_and_failures_are_atomic` now shows a codestream
with a damaged late packet described from its headers,
with its decode refused without writing caller storage.
`retired_ht_reduced_roi_header_mutations_keep_their_answers` pins the general
path's answers to the header mutations of the deleted R15 codestream test,
in both component domains. On the full local
Layer 2 journey at catalogue `58011c9`, suite revision 25, every count again
equals that of the retirement's base revision, as listed above, with an
unchanged inspection table. Only DS0 Class 0 P0.06 changes, from
`ht-reduced-roi` to `general-part1`, and from peak/MSE 27/50.1348 to
28/46.6543, within its limits of 109/743; every other record keeps its
route, verdict, peak error and MSE. With `--caller-owned-output`, DS0 Class 0
qualifies 18 of 18.

R9 `part1-p0-13-high-component-progression` and R10
`part1-p0-10-subsampled-reversible-mct` are retired. Their admission
predicates are kept, and the domain adapter serves the image-domain
component-zero requests they admit, raw or from a JP2 file; for P0.10 a
shape adapter keeps the 64-by-64 native description, and
`decode_component_info` keeps both routes' refusal.
`retired_classic_component_zero_outputs_are_reproduced` in
`route_parity_tests.rs` pins the digests the routes returned on their
fixtures, raw and wrapped, with equal descriptions and caller-owned output.
`inputs_just_outside_the_classic_component_zero_admissions_keep_their_answer`
shows that another component selection, a quality-layer limit, best-effort
decoding, interleaved output or a component registration still receives the
general path's image-domain answer or its existing refusal, and
`retired_classic_component_zero_mutations_keep_their_answers` pins the answers
to the truncation, tile-part and packet-header mutations and the second ROI
shift that the deleted codestream tests held. No Part 4 record reaches either
route, because the runners compare Class 0 P0.10 and P0.13 in the codestream
domain. On the full local Layer 2 journey at catalogue `58011c9`, suite
revision 25, every count again equals that of the retirement's base revision,
as listed above, with an unchanged inspection table, and every record keeps
its route, verdict, peak error and MSE: Class 0 P0.10 stays on
`general-part1` at peak/MSE 3/0.4597 and P0.13 at 0/0. With
`--caller-owned-output`, DS0 Class 0 qualifies 18 of 18.

R17 `part1-p0-08-heterogeneous-reversible`, R18
`part1-p0-07-progression-change` and R21 `part1-multitile-region` are
retired. Before R17 was deleted, its synthetic fixture was re-authored with
non-zero samples, so that its digests pin decoded data.
`retired_part1_p0_08_and_p0_07_outputs_are_reproduced` in
`route_parity_tests.rs` pins the digests that R17 and R18 returned on their
fixtures, raw and in a JP2 file and in both component domains, with equal
descriptions and caller-owned output, and
`retired_part1_p0_08_and_p0_07_mutations_keep_their_answers` pins the answers
to the marker, quantisation and truncation mutations that the deleted
codestream and admission tests held. The public dispatch never reached R21:
`retired_multitile_region_public_answer_is_unchanged` pins the digests of
the general path's answer on its fixture, raw and in a JP2 file, with the
component descriptor's `x_origin` of 2. On the full local Layer 2 journey at
catalogue `58011c9`, suite revision 25, every count again equals that of the
retirement's base revision, as listed above, with an unchanged inspection
table. Class 0 P0.07 and P0.08 move to `general-part1` with unchanged
peak/MSE of 0/0 and 5/2.6078, and every other record keeps its route,
verdict, peak error and MSE. With `--caller-owned-output`, DS0 Class 0
qualifies 18 of 18.

R19's four branches, `part1-reduced-reversible-mct`,
`part1-reduced-irreversible-mct`, `part1-reduced-heterogeneous-irreversible`
and `part1-reduced-roi-irreversible`, are retired. The admission predicates
of the P0.14 and P0.04 shapes are kept, and the domain adapter serves the
requests they admit, raw or from a JP2 file, with
`before_component_transform` set; the general Part 1 path serves the P0.05
and P0.06 shapes. `retired_part1_reduced_component_outputs_are_reproduced`
in `route_parity_tests.rs` pins the digests that the P0.14, P0.04 and P0.05
branches returned on their fixtures, raw and in a JP2 file and in both
component domains, with equal descriptions and caller-owned output. On the
P0.06 fixture it pins the general path's samples, whose `ImageInfo` and
component descriptors have the digests the branch returned
([P0.06 ROI reconstruction](#p006-roi-reconstruction)).
`retired_part1_reduced_component_mutations_keep_their_answers` pins the
general path's answers to the size, marker, quantisation, coding-style,
progression, precinct, ROI and truncation mutations that the deleted
codestream tests held. One of those answers changed: a codestream of the
P0.04 shape whose image and tile are 131,200 samples square is still refused
as an `Unsupported` marker segment, but with the general path's bound of
256 Mi decoded samples per request in place of the route's precinct-state
limit.
On the full local Layer 2 journey at catalogue `58011c9`, suite revision 25,
every count again equals that of the retirement's base revision, as listed
above, with an unchanged inspection table. Class 0 P0.04 and P0.14 move to
`general-part1-domain-adapter` at unchanged peak/MSE of 30/48.5702 and 0/0,
and P0.05 to `general-part1` at 3/0.3535. Class 0 P0.06 moves to
`general-part1` and from peak/MSE 27/50.1348 to 28/46.6543, within its limits
of 109/743. Every other record keeps its route, verdict, peak error and MSE.
With `--caller-owned-output`, Class 0 Profile 0 qualifies 16 of 16 and DS0
Class 0 18 of 18.

R2 `jp2-high-precision-greyscale` and R3 `jp2-sycc-420` are retired, and the
general presentation renders every file they rendered.
`retired_high_precision_greyscale_and_sycc_420_outputs_are_reproduced` in
`route_parity_tests.rs` pins the digests that the routes returned on their
fixtures in both layouts: 9-, 12- and 16-bit greyscale, two 5 by 3 sYCC 4:2:0
files, one of whose conversions clips, and a 129 by 65 sYCC 4:2:0 file of two
reversible decomposition levels. Their descriptions, caller-owned output and
component-descriptor refusal are equal.
`retired_high_precision_greyscale_and_sycc_420_mutations_keep_their_answers`
pins the answers to the subsampled-greyscale and component-registration
neighbours that the deleted parity tests held, and to truncation, byte-flip,
bits-per-component and zero-registration mutations. It also pins the one
changed answer: irreversible sYCC 4:2:0 files larger than one sample, which
R3 admitted but failed with an internal invariant, now render.
`htj2k_workspace_entry_points_still_decline_retired_high_precision_greyscale`
pins that `decode_htj2k_with_workspace` still declines the greyscale files
with `Ok(None)` and refuses their subsampled and irreversible neighbours as
before. On the full
local Layer 2 journey at catalogue `58011c9`, suite revision 25, every count
again equals that of the retirement's base revision, as listed above, with an
unchanged inspection table. Annex G JP2 file 3 moves to `general-part1` in
every rendered run and stays bit-identical, at peak error 1 within its limit
of 4, and every other record keeps its route, verdict, peak error and MSE. With
`--caller-owned-output`, Class 0 Profile 0 qualifies 16 of 16 and DS0 Class 0
18 of 18.

R1 `jp2-presentation` is retired, and the general presentation renders every
file it rendered. `retired_jp2_presentation_outputs_are_reproduced` in
`route_parity_tests.rs` pins the digests that the route returned on its
palette and straight-alpha fixtures in both layouts, with equal descriptions,
caller-owned output and component-descriptor refusal, and keeps the deleted
test's premultiplied-opacity neighbour.
`retired_jp2_presentation_mutations_keep_their_answers` pins the answers to
the deleted test's 100-entry and one-entry palettes, whose indices fall
outside the table, and to truncation, byte-flip, palette, component mapping
and channel definition mutations. The vectors in
`crates/emuella-j2k-test-support/tests/jp2_presentation.rs` now expect route
`general-part1`. No Part 4 point reached the route. On the full local Layer 2
journey at catalogue `58011c9`, suite revision 25, every count again equals
that of the retirement's base revision, as listed above, every record keeps
its route, verdict, peak error and MSE, and Annex G JP2 file 3 stays
bit-identical, at peak error 1 within its limit of 4. With
`--caller-owned-output`, Class 0 Profile 0 qualifies 16 of 16 and DS0 Class 0
18 of 18.

R22 `compatibility-crop` is retired, and the general Part 1 path serves every
request it served. `retired_compatibility_crop_outputs_are_reproduced` in
`route_parity_tests.rs` pins the digests that the crop returned on a
three-component 9/7 codestream with the irreversible component transform,
for the whole image and for a region of two reordered components, at full
resolution and at a reduction of zero levels, and on a three-component HTJ2K
codestream, raw and in JPH, for the whole image and for a window of one
component. On the HTJ2K and JPH fixtures the descriptor digests are compared
with `source_component` cleared, and the test requires the general path's
descriptors to name each selected component, the change the owner accepted.
It also pins the general path's answers to the deleted test's neighbours: a
quality-layer limit and a codestream-domain request on the 9/7 fixture, a
quality-layer limit on the raw HTJ2K fixture, a quality-layer limit and a
reduction on the JPH fixture, and a tile outside the grid, which keeps its
`InvalidParameter` refusal. `native_grid_jph_partial_requests_stay_refused`
in `lib.rs` pins that a JPH file that inspection reports as unsupported,
wrapping a native component-grid codestream alone, with a palette and
component mapping or with a second codestream, keeps its partial refusals
without writing caller storage.
`retired_crop_requests_are_described_by_the_general_plan` in `lib.rs`
requires the general path's partial plan to describe those
requests, and `retired_crop_region_requests_are_bounded_by_their_own_output`
in `decode_limit_tests.rs` that a region request is bounded by its own
output rather than by the full image the crop decoded. No Part 4 point reached
the crop. On the full local Layer 2 journey at catalogue `58011c9`, suite
revision 25, every count again equals that of the retirement's base revision,
as listed above, with an unchanged inspection table, and every record keeps
its route, verdict, peak error and MSE. With `--caller-owned-output`, Class 0
Profile 0 qualifies 16 of 16 and DS0 Class 0 18 of 18.

R11 `owned-baseline` is retired with its region-selected and layer-limited
forms, and the general Part 1 path serves every request it served.
[Owned baseline route](#owned-baseline-route) describes the tests that pin
its answers. On the full local Layer 2 journey at catalogue `58011c9`, suite
revision 25, every count again equals that of the retirement's base revision,
as listed above, with an unchanged inspection table, and every record keeps
its verdict, peak error and MSE. These points move to `general-part1`, in the
native and the `--caller-owned-output` runs alike: Class 0 P0.01, P0.02,
P0.11, P0.12 and P0.16; Class 1 P0.01, P0.02, P0.09, P0.11, P0.12, P0.14
(components 0 to 2) and P0.16; and Class 1HF `hifi_p1_02` (components 0 to
2). Annex G JP2 files 1 and 4 move in the rendered run. Every other record
keeps its route.

### P0.06 ROI reconstruction

The retired P0.06 branches of R15 and R19 reconstructed ROI coefficients with
the reconstruction parameter at zero, and the general path at one half.
ISO/IEC 15444-1:2024 E.1.1.2 (equation E-6, PDF page 130, retrieval
`34e5d1639b9f121807e620c001893ca9d2c8f977`) leaves that parameter to the
decoder. H.1 (steps 3 and 4, PDF page 156) realigns an ROI coefficient's
bits and updates its count of decoded bit-planes, which equation E-6 then
reconstructs with that parameter.
On both P0.06 points (classic and DS0 HTONLY) the two decodes therefore
differ in their samples. Against the reference, the bounded route gives peak
27 and MSE 50.1348, and the general path peak 28 and MSE 46.6543. Both are
within the P0.06 limits of 109 and 743. The project-authored synthetic
fixtures show the same cause: R19's fixture differs in 154 of its 1,105
samples, each by 1, and R15's reduced-ROI fixture in 115 of its 117
samples, by up to 132.
`reduced_roi_outputs_differ_only_in_the_reconstruction_parameter` in the
codestream crate's `ht_reduced_roi.rs` shows that the general path
equals an independent oracle with the parameter one half on every R15
fixture shape, and that the oracle with zero reproduces the digest of the
samples R15 returned.
`p0_06_outputs_differ_only_in_the_reconstruction_parameter` in the codestream
crate's `general_part1.rs` shows the same for R19: with the
parameter at zero, the general path reproduces the digest of the samples R19
returned on its fixture, and with one half it differs in exactly those 154
samples. A probe of the public partial API showed that the parameter at zero
also reproduces R19's samples on every mutated neighbour of the fixture that
R19 served. Both branches are retired on that evidence.

The general path refuses the full-resolution decode of R15's four-layer
65×97 reduced-ROI fixture, and rightly: that fixture is not a conformant
codestream. It places each resolution of each component in one of its four
layers but codes every code-block inclusion tag tree as if in the first
layer. The tag tree carries the layer in which a code-block is first
included and is coded up to the current layer (ISO/IEC 15444-1:2024 B.10.4,
PDF page 92), so in a later layer's packet a decoder reads beyond a
not-included code-block's tag tree. In component two this makes an all-zero
code-block appear included, with a zero bit-plane count that puts its
cleanup pass below its sub-band's least significant bit-plane
(ISO/IEC 15444-1:2024 B.10.5 and E.1, equation E-2, PDF pages 92 and 129;
ISO/IEC 15444-15:2019 7.6 and B.3, PDF pages 30–31 and 41, retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`). Every request that reconstructs
that code-block is refused as invalid. Component zero, which R15 served, has no
such code-block and decodes on both paths, and the one-layer fixture of the
same shape decodes at full resolution, as
`four_layer_reduced_roi_fixture_signals_an_impossible_cleanup_pass` shows.
No input that R15 served is refused by the general path at the same
request.

### Equivalence by point

Peak and MSE are against the Part 4 reference. Times are in milliseconds and
memory in MiB, each given as bounded / general.

| Point | Route | Size | Bounded peak / MSE | General peak / MSE | Bit-identical | Time | Peak memory |
|---|---|---|---|---|---|---|---|
| C0 P0.04 | R19 `part1-reduced-irreversible-mct` | 80×60 | 30 / 48.5702 | 30 / 48.5702 | yes | 2.2 / 2.5 | 12.6 / 12.6 |
| C0 P0.05 | R19 `part1-reduced-heterogeneous-irreversible` | 128×128 | 3 / 0.3535 | 3 / 0.3535 | yes | 4.7 / 5.1 | 12.6 / 12.6 |
| C0 P0.06 | R19 `part1-reduced-roi-irreversible` | 65×17 | 27 / 50.1348 | 28 / 46.6543 | samples differ | 0.9 / 1.0 | 12.5 / 12.6 |
| C0 P0.07 | R18 `part1-p0-07-progression-change` | 128×128 | 0 / 0 | 0 / 0 | yes | 5.5 / 3.7 | 12.6 / 12.5 |
| C0 P0.08 | R17 `part1-p0-08-heterogeneous-reversible` | 17×96 | 5 / 2.6078 | 5 / 2.6078 | yes | 4.4 / 6.4 | 12.6 / 14.7 |
| C0 P0.10 | R10 `part1-p0-10-subsampled-reversible-mct` | 64×64 | 3 / 0.4597 | 3 / 0.4597 | samples and descriptors; `ImageInfo` differs | 1.4 / 1.5 | 12.5 / 12.6 |
| C0 P0.13 | R9 `part1-p0-13-high-component-progression` | 1×1 | 0 / 0 | 0 / 0 | yes | 1.0 / 0.9 | 12.5 / 12.5 |
| C0 P0.14 | R19 `part1-reduced-reversible-mct` | 13×13 | 0 / 0 | 0 / 0 | yes | 0.6 / 0.6 | 12.6 / 12.6 |
| DS0 C0 P0.02 | R6 `ht-native-component-grid` | 64×126 | 0 / 0 | 0 / 0 | yes | 1.0 / 1.1 | 12.6 / 12.6 |
| DS0 C1 P0.02, component 0 | R6 `ht-native-component-grid` | 64×126 | 0 / 0 | 0 / 0 | yes | 0.8 / 1.2 | 12.6 / 12.6 |
| DS0 C0 P0.03 | R13 `ht-roi-window` | 128×128 | 0 / 0 | 0 / 0 | yes | 1.0 / 1.1 | 12.5 / 12.5 |
| DS0 C0 P0.04 | R15 `ht-reduced-six-level-irreversible-mct` | 80×60 | 30 / 48.5702 | 30 / 48.5702 | yes | 1.7 / 1.9 | 12.6 / 12.6 |
| DS0 C0 P0.05 | R15 `ht-reduced-scalar-derived` | 128×128 | 3 / 0.3535 | 3 / 0.3535 | yes | 5.8 / 6.4 | 12.6 / 12.6 |
| DS0 C0 P0.06 | R15 `ht-reduced-roi` | 65×17 | 27 / 50.1348 | 28 / 46.6543 | samples differ | 1.0 / 1.0 | 12.6 / 12.5 |
| DS0 C0 P0.07 | R13 `ht-roi-window` | 128×128 | 0 / 0 | 0 / 0 | yes | 17.6 / 9.9 | 12.7 / 12.6 |
| DS0 C0 P0.08 | R15 `ht-reduced-heterogeneous-reversible` | 17×96 | 5 / 2.6078 | 5 / 2.6078 | yes | 9.2 / 9.8 | 12.6 / 14.6 |
| DS0 C0 P0.09 | R15 `ht-reduced-two-level-irreversible` | 5×10 | 1 / 0.02 | 1 / 0.02 | yes | 0.8 / 0.7 | 12.6 / 12.0 |
| DS0 C0 P0.10 | R16 `ht-codestream-component-zero` | 64×64 | 3 / 0.4597 | 3 / 0.4597 | yes | 1.9 / 1.1 | 12.6 / 12.5 |
| DS0 C0 P0.13 | R16 `ht-codestream-component-zero` | 1×1 | 0 / 0 | 0 / 0 | yes | 1.8 / 1.0 | 12.6 / 12.6 |
| DS0 C0 P0.14 | R15 `ht-reduced-two-level-reversible-mct` | 13×13 | 0 / 0 | 0 / 0 | yes | 0.8 / 0.6 | 12.6 / 12.5 |
| DS0 C0 P0.15 | R13 `ht-roi-window` | 128×128 | 0 / 0 | 0 / 0 | yes | 1.1 / 1.2 | 12.6 / 12.6 |
| Annex G JP2 file 3 | R3 `jp2-sycc-420` | 480×640 | 1 / - | 1 / - | yes | 44.4 / 45.8 | 12.6 / 12.6 |

Every point passes its limits on both paths, and the general path stays within
the resource acceptance on every point. The rendered comparison has a peak
limit only, so it has no MSE.

## Inline packet markers

The native subsampled and unit-sampled component paths consume inline SOP and
EPH syntax at structurally known packet boundaries. The unit-sampled profile
admits the same validated default or explicit precinct geometry with and
without a bounded POC override. SOP remains optional for each packet when COD
permits it; an observed `Nsop` must equal the packet's tile-scoped 16-bit
sequence value, including packets that omit SOP. EPH is required immediately
after every inline packet header when COD signals it. Marker length, sequence,
placement, truncation, signalling, packet-body bounds, and PLT agreement are
checked before Tier-1 reconstruction.

An explicit precinct dimension may be nominally smaller than the declared
code-block dimension only when the actual sub-band boundary clips the
code-block to one precinct in that axis. Geometry that would let a code-block
cross an actual precinct boundary remains unsupported. Empty high-frequency
sub-bands produced when a decomposition reaches a very small component extent
have no code-block or packet-header state.

This behaviour follows ISO/IEC 15444-1:2024, Annex A, A.6.1 and A.8.1–A.8.2,
Tables A.12–A.13 and A.40–A.41, and Annex B, B.10.8, PDF pages 46–49, 60–61,
and 93–95. The canonical transcription consulted for this implementation was
retrieval revision `34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed
bundle `1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose
and synthetic fixtures are project-authored and do not reproduce ISO
expression.

Packed packet headers, SOP with explicit precincts, multiple tile parts in this
inline-marker profile, and encoder-side SOP/EPH production remain outside this
increment. Synthetic default-precinct regressions exercise SOP-only, EPH-only
and combined signalling both with and without the bounded POC path. A separate
decoded regression covers EPH with explicit precincts. The suite also
preserves fail-closed handling of malformed lengths, sequence and placement
errors, duplicate or unsignalled markers, missing required EPH, unqualified
SOP/precinct combinations, and unsupported tile-part topology. Other decoder
profiles retain their existing packet-marker support boundary.

The native `HTONLY` lossless path reuses this same inline packet walker for
SOP-only, EPH-only and combined packets within its existing single-effective-
precinct profile. Marker admission does not widen its reversible-transform,
tile, component, decomposition, progression or precinct-topology boundaries.
Project-authored HT fixtures cover zero and three decompositions, malformed and
unsignalled markers, sequence and duplication errors, and PLT packet-boundary
crossings. The bounded profile requires coding style to come from the main
header: any tile-header COD is rejected before packed-header or SOP/EPH
validation, including an otherwise identical override with unchanged marker
flags.

## Bounded tile-header Maxshift

The byte-verified bounded-POC selective component path accepts the single
tile-header RGN assignment required by P0.03: tile 0, component 0, Maxshift
style `Srgn=0`, and `SPrgn=7`. It increases that tile-component's Tier-1
available magnitude-plane count by seven, then realigns each signed decoded
coefficient exactly once before coefficient placement and inverse reversible
5/3 synthesis. Magnitudes at or above `2^7` are shifted right while their sign
is preserved; smaller background magnitudes remain unchanged.

This behaviour follows ISO/IEC 15444-1:2024, Annex A, A.6.3 and Tables
A.24–A.26; Annex A, Table A.45; Annex D, D.2.1–D.2.2; Annex E, E.1; and Annex
H, H.1, PDF pages 51–52, 63, 119–120, 129–130, and 156. The canonical
transcription consulted for this implementation was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose and
synthetic fixtures are project-authored and do not reproduce ISO expression.

The same bounded path recognises and validates the optional main-header CRG
component-pair syntax as informational metadata. ISO/IEC 15444-1:2024, Annex
A, A.9–A.9.1 and Table A.42, PDF pages 61–62, states that CRG has no effect on
codestream decoding. The selected raw component samples therefore remain
unchanged. Rendered registration, component placement and resampling remain
unsupported except for sYCC and [colour code points](colour-code-points.md) with
chroma, whose subsampled channels the
[general presentation](jp2-presentation.md#subsampled-sycc) holds on the image
grid.

Synthetic POC-plus-SOP regressions cover signed coefficient realignment,
windowed and full selected output, unaffected tiles, exact reconstruction, and
fail-closed malformed lengths, selectors, reserved styles, duplicate or
main-header assignments, shifts outside the locked path, missing POC, and
unrepresentable plane widths. General ROI masks, main-header or multi-part RGN
precedence, other tile/component/shift assignments, irreversible or HT paths,
encoder-side ROI production, and other decoder profiles remain outside this
increment.

## Reversible QCD magnitude planes

The classic decoder resolves every LL, HL, LH, and HH sub-band through one
quantisation calculation. For reversible no-quantisation, the available
magnitude-plane count combines the QCD guard-bit field and the sub-band
exponent, with one deducted from their sum. Packet-header missing-MSB state is
then deducted by the shared Tier-1 contract. Impossible subtraction and coding
pass counts above the resulting cumulative bit-plane capacity remain errors;
valid layer truncation may contribute fewer passes. A non-empty contribution
with more than 30 reconstructed magnitude planes is also rejected because the
current checked and packed classic coefficient stores cannot represent a wider
result without colliding with their signed 32-bit boundary.

This behaviour follows ISO/IEC 15444-1:2024, Annex A, A.6.4 and Tables
A.28–A.29; Annex B, B.10.5–B.10.6; Annex D, D.2–D.3; and Annex E, E.1 and
E.1.2, PDF pages 52–53, 92–93, 119–120, and 129–130. The canonical
transcription consulted for this implementation was retrieval revision
`34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`). The implementation prose and
synthetic fixtures are independently project-authored and do not reproduce ISO
expression.

The synthetic regressions qualify guard-bit values below, at, and above the
historical two-bit case, the maximum syntactic magnitude width, consistent
application across resolved sub-bands, exact and excessive coding-pass bounds,
impossible missing-MSB or zero-width claims, and fail-closed dispatch across
the checked and both packed decoder backends when the current coefficient
representation is too narrow. Other packet or quantisation extensions remain
outside this increment.

## Reserved parameterless marker basis

The project-authored parser regression for `0xFF30`–`0xFF3F` records the rule
behind the `p0_02.j2k` repair without copying conformance bytes. ISO/IEC
15444-1:2024, published normative core, Annex A, A.1.2 and A.1.3, PDF pages
32–33, classifies that range as parameterless markers and requires decoders to
skip them. The canonical transcription used for the change was retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977` (reviewed bundle
`1a7a03799078b476bf38e91786b979059b4c533d`).

ISO/IEC 15444-4:2024, published conformance-testing authority, Annex C,
C.2.1.1 and Table C.1, PDF page 31, identifies `p0_02.j2k` as a positive
Profile-0 decoder test with a reference result. Informative C.2.1.4 and Table
C.2, PDF page 32, identify the reserved marker among the syntax it exercises.
That transcription was retrieval revision
`725ecba70e5d03eff3f6ce9626bb9cb08dd4e0c7` (reviewed bundle
`7b3d8d60cd4d4f6c056cd108d928b7f99f492aa9`). The smoke result proves only
that metadata inspection accepts this valid syntax; it does not prove decoded
pixels or every other feature in that conformance input.

## Irreversible HT foundation checks

The [foundation contract](ht-lossy-foundations.md) describes the shared low-level
encoder and full native decoder behind the additive public lossy HT API.
Ordinary codestream and core tests cover the selected rate and resource bounds,
strict neighbours, all four sample families, raw/JPH, both output layouts and
atomic padded caller output, including a final-component entropy failure.
The lossless HT matrix and locked DS0 qualification remain separate gates.
Historical calibration measurements retain their exact original source pins.

## Public irreversible HT qualification

The [public API contract and recipe](ht-lossy-public-api.md) cover the complete
preselected 264-cell matrix through `ImageView`: 96 main, 120 pattern boundary,
12 U16 extreme, 12 maximum-resource and 24 minimum-budget cells. All successful
cells repeat raw and JPH encoding, agree across input layouts, expose identical
raw container payloads and decode natively in both output layouts. Shape,
workspace and padded caller routes agree with owned decoding. Truncation leaves
caller storage unchanged, and the foundation's separate late entropy failures
still exercise atomic publication after component reconstruction has begun.

The ordinary smoke enforces exact rational NMSE ceilings, non-increasing
distortion across its successful rate sequence and rate budgets while
exercising raw/JPH repeatability and the owned, shape, workspace and padded
caller decode routes. The mandatory optimised canonical and hosted-CI gate
enforces those properties across all cells and retains the complete expected
success/failure dispositions. Both share the calibration pattern generator
rather than storing fixtures. An ignored export test reproduces that same
complete matrix as project-authored source, Emuella raw/JPH, and canonical
native bytes outside the source tree. It never executes another codec.
Independent full-matrix decoding and locked-corpus qualification remain
separate authorised gates; native self-decoding does not prove interoperability.

## Reading our files with other programs

For feature-level comparisons use the [optional probes](interop-probes.md).
Their offline tests run in the source check. Live comparisons need a clean
checkout, private output space and the relevant authorised tools. They do
not run in CI. Each guide distinguishes the samples, operations and
implementations compared. Keep informal survey results separate.

`python3 scripts/run-interoperability.py` encodes pictures of its own with the
command line, of Part 1, Part 15, a JPX file and a movie, and lets the installed
OpenJPEG (`opj_decompress`), OpenJPH (`ojph_expand`) and FFmpeg decode them as black
boxes. It prints a table of what each could read, and whether it gave the samples
that were encoded. Build the command line for release first, or name one with
`--emuella`.

The run is optional and is no part of CI or of the canonical gate. It fails only
when our own command line does: a program that is missing, refuses a file or gives
other samples is an entry in the table, and the standard decides who is right. All
files go when it ends. `--keep DIRECTORY` keeps them and what the programs printed,
outside the repository, where [they have to stay](#optional-corpus-verification).

## Reduced lossy U16 qualification

`ht_lossy_tests::lossy_ht_u16_greyscale_reduced_acceptance_matrix` uses only
the shared project-authored generator. It enumerates smooth ramp, structured
texture, zero/maximum high contrast and high-entropy rows at 1, 2 and 4 bpp,
with explicit expected success or matrix `EncoderRateUnattainable` assertions.
Every successful row exercises discard one and two through metadata, component
descriptors, repeated owned output, the internal prepared executor, a reusable
workspace and padded caller storage. Odd, even and non-power-of-two dimensions
are included; a 1024 × 1024 row proves the 256 × 256 discard-two geometry.

The companion neighbour test covers zero discard, discard above two, region,
tile and layer requests, JPH, RGB, U8, signed input, rendered/default mode,
unsupported component selections, interleaving, altered origins/profile,
decomposition, coding, transform, quantisation and extra layers. Invalid
requests, truncation and corrupt retained entropy at each discard preserve all
caller bytes. The same failed workspace is then reused successfully. Existing
full-resolution lossy raw/JPH, reversible HT, ROI, legacy reduced and classic
Part 1 tests remain independent regression evidence.

## Independent NITF source interoperability

The optional `independent_nitf` integration test consumes the testdata-owned
version-one pack at runtime. Four lossless native outputs match complete
independent pixel hashes; lossy U11 output is compared with an integrity-bound
independent PGM at a one-code-value peak limit. All five profiles compare three
regions with complete same-source output at full resolution and discard one/two.
Ordinary tests remain self-contained. See
[the calibration and reproduction record](independent-nitf-ingestion-calibration.md)
for exact inputs, limits, commands and the separate reduced-output claim.
