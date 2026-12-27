# Release preparation

Review [application compatibility](application-api.md#reviewing-changes)
against the previous revision and any published baseline. Include the
affected interfaces, version decisions and migration examples in the release
notes. The [first-release proposal](application-api.md#proposed-first-release-policy)
includes the [supported JPIP HTTP API](application-api.md#jpip-http-decision).
Publication of the selected packages requires separate approval.

Use one reviewed commit and a clean checkout. Only consider binaries built
on the public hosted runners for distribution. Local builds can embed private
paths in machine code and SBOMs. Review the unpacked files, including binaries
and generated metadata, for private paths and unintended payloads. Never
upload locally built packages from a private checkout.

Complete these checks before seeking approval.

1. Run `sh scripts/check.sh` from the clean candidate checkout and retain its
   reported commit/tree identities. The [canonical gate](../CONTRIBUTING.md#canonical-verification)
   verifies a disposable committed-source export. The public-tree audit accepts only reviewed UTF-8
   source/text formats and named legal files; it rejects unknown suffixes,
   binary content, links, and non-regular files by default.
2. Confirm package versions, files, licences and notices. Run
   `python3 scripts/generate-binary-dependency-notices.py --check` against the
   locked dependency graph. Keep the [source provenance](../THIRD_PARTY.md)
   and the approved set of OpenJPH-derived modules unchanged.
3. Install the pinned Rust 1.99.0 and the minimum 1.97.1 toolchains. Populate
   Cargo's download cache with `cargo fetch --locked`. Run
   `cargo package --workspace --locked`, then run
   `python3 scripts/check-package-contents.py`. The checker applies the same
   fail-closed content policy to every regular member of every completed
   `.crate` archive. It checks the source revision and member paths, compares
   original files with the checkout and checks the normalised manifest.
   All 16 archives are checked, including the unpublished test helper.
   Do not add `--no-verify`: Cargo's default verification
   extracts and builds the generated package, checking that it can be built
   from the packaged source rather than the workspace checkout.
   Use a new checkout, at a path where no other commit was packaged. Cargo keeps
   its unpacked copies of our crates by path and version, and would build the
   later commit with the crates of the earlier one. Use a fresh target too.
4. Exercise the packaged libraries in a clean temporary consumer with
   `python3 scripts/use-crates.py`. It unpacks the archives of step 3, and builds
   and runs programs that depend on them, outside the repository and without the
   network. It first checks the chosen archives, omits the test helper from
   the consumer registry and supplies the locked external crates from the
   cache. Both compilers run [Getting started](getting-started.md) with
   defaults. They also run the HT and JPIP consumer with defaults, without
   defaults, and with parallel, SIMD and HTTP together. Without defaults
   the query still parses and HT encoding must report the documented
   [feature limitation](rust-api.md#features-layers-and-local-api-reference).
5. Build, inspect and use the [binary packages](#binary-packages) on Linux and on
   Windows.
6. Preserve the exact source and tree, workflow run, runner, compiler,
   lockfiles, feature selections, artefact hashes, member inventories,
   binary hashes, metadata and consumer results before the uploads expire.
   A new build needs new verification, including another dry run on the
   selected revision. Obtain explicit publication authority separately.

The `emuella-j2k release dry run` workflow runs steps 3 to 5 with read
access on the selected revision. Verify its actual commit. It publishes
nothing. Its packages stay with the run for seven days.

## Binary packages

| Script | Makes | Uses it to |
| --- | --- | --- |
| `python3 scripts/package-cli.py` | An archive of `emuella-j2k` | Exercise PNM and PNG round trips, JSON, damaged input, overwrite refusal and forced replacement |
| `python3 scripts/package-c-library.py` | An archive of the C library | Compile and run the C and C++ consumers |
| `python3 scripts/package-python.py` | A wheel, and the source distribution | Run binding tests from the wheel and an independent source rebuild |

Each builds for the system that it runs on, Linux or Windows. Each leaves the
package and its evidence in `target/release-evidence`, or in the directory that it
is given, and uses the package in a temporary directory outside the repository, in
an environment without the variables of Cargo, Python and `pkg-config`. The last
needs maturin 1.14.1 beside the Python that runs it. Install the Rust
toolchain with `share/doc/rust/COPYRIGHT-library.html`. Linux needs
`readelf` and `nm`, Windows needs the x64 Visual Studio tools. Use
Python 3.11 or later to run the scripts.

There is one wheel for each system, for the
[stable ABI](python-binding.md#versions-of-python). The last script installs and
tests it with the Python that runs the script, or with each that is named after the
directory for the evidence. The dry run names 3.10, 3.11, 3.12, 3.13 and 3.14:

```sh
python3 scripts/package-python.py EVIDENCE_DIRECTORY python3.10 python3.14
```

Each installation uses the same wheel digest and the [pinned NumPy floor](python-binding.md#numpy)
for that interpreter. The installed module and native extension must resolve
inside the fresh environment and match their archive hashes before running
the binding tests. The dry run sets `EMUELLA_RELEASE_CLI` to
`target/release-evidence/cli` to include the packaged command in loopback
JPIP tests. Without it, those tests are skipped. The results and skip reasons
are in `installed-wheel.txt` and `installed-rebuilt-wheel.txt`.

For the rebuild, the script gives pip the finished source archive in a new
virtual environment with its own maturin installation and empty Cargo target.
The source distribution includes its PEP 517 backend. It adds the compiler's
Rust notices to wheel metadata and contents at build time. Use
`python -m pip wheel --no-deps PATH_TO_SOURCE_ARCHIVE` to exercise that
backend. The dry run installs and tests this second wheel on CPython 3.13.
Treat it as rebuild evidence only.

The inspectors permit only the declared members, and a compiled one only when its
bytes have the SHA-256 of what the build left. Every file that a `NOTICE` names has
to be in the same package, at the path that it gives.

The CLI and C archives use `.tar.gz` on Linux and `.zip` on Windows. Each
has the licences, the notices and the inventory of the crates that are compiled in.
`RUST-LIBRARY-NOTICES.html` is the toolchain's own file of notices for the Rust
standard library. Both wheels must include an exact copy in their
`.dist-info/licenses` directory and name it in `METADATA` and `RECORD`.

The archive of the C library also has:

- `include/emuella_j2k.h`
- `lib/libemuella_j2k_capi.so` and `.a` on Linux. On Windows,
  `bin/emuella_j2k_capi.dll` with `lib/emuella_j2k_capi.dll.lib` to import it, and
  the static `lib/emuella_j2k_capi.lib`
- `lib/pkgconfig/emuella-j2k-capi.pc`, which describes them wherever the archive is
  unpacked

The C check relocates the unpacked library and uses real `pkg-config` or
`pkgconf` on both systems. Set `PKG_CONFIG` to the executable if needed.
On Windows the workflow uses the native executable in the hash-pinned
[Windows wheel](../scripts/pkgconf-windows.txt). Its flags are translated
for MSVC. On both systems select the static library explicitly and add the
private flags from `--static --libs`. The shared import flags select the
dynamic library by default. A deliberate unresolvable `Requires` field must
fail even though the script's own reader accepts it.

Keep commit `15123490ea87cfdb9e9b8d92535f4502cc6441d7` available in the
checkout for the historical header and consumers. Both generations run
C11 and C++17 layout assertions and functional checks with both linkage
modes. Each process reports the loaded module. Shared clients must load
the relocated file and static clients must run without a codec DLL or
shared object. Check `exports.txt` against the current allowlist.

The `*-runtime.json` files record direct ELF dependencies and required glibc
symbol versions or Windows DLL imports for the command, shared C library
and both Python extensions. Compare the Linux wheel tag with the measured
glibc requirement. Windows needs the Visual C++ runtime, which the archives
omit. The Python extension must import `python3.dll` on Windows. These checks
cover the tested hosts and do not establish a minimum operating system or
test older systems.

The C API's fixture tests and `generate-native-fixture` example are workspace
development targets backed by the unpublished test-support crate. Its path-only
development dependency is omitted from the normalised C API archive manifest;
Cargo verifies the packaged library, while source-checkout and native consumer
checks exercise those fixtures. Keep that helper unpublished and unversioned in
the C API dev-dependency unless its packaging contract deliberately changes.
The public-tree manifest audit constrains cargo-deny's path wildcard exception
to this exact dependency and unpublished member; every other local dependency
must retain its registered member and explicit version.

For an approved registry release, follow the [Cargo dependency order](application-api.md#cargo-dependency-order).
Make `emuella-jpip-http` available after the facade and protocol and before
either the CLI or Python Cargo package. The hosted binary builds and Python
source distribution use workspace sources and can ship independently of
those registry packages.

## Cargo archive staging versus release qualification

The current release process has only the verified route above. Neither the
release checklist nor `.github/workflows/release-dry-run.yml` invokes
`cargo package --no-verify`, and no local-registry staging tool is currently
part of this repository. The flag appears below only to define the restricted
status of a possible future staging step.

If interdependent workspace packages later require bootstrapping through a
temporary local registry, keep these as two visibly separate stages:

1. **Local-registry archive generation only.** `cargo package --no-verify` may
   be used only to produce inputs for the temporary registry. Put those
   archives in a staging-only directory; do not copy them into release evidence
   and do not publish them.
2. **Mandatory release qualification.** Package each crate in dependency order
   against the temporary registry without `--no-verify`. For every resulting
   archive, inspect its member list and exact legal-file inventory, unpack it,
   build it, run its applicable tests or clean packaged-consumer tests, and
   retain the qualified archive's hash as release evidence.

Success in stage 1 establishes only that an archive was generated. It does not
establish that the packaged source is self-contained, builds, passes tests, or
has the required legal files, and is never sufficient authority to publish.

An otherwise rejected source-tree payload requires an exact repository-relative
entry and expected SHA-256 in `PUBLIC_TREE_HASH_EXCEPTIONS` in
`scripts/audit-public-tree.py`. Adding or changing an exception is a policy
change that must be reviewed with the payload. Do not broaden the suffix or
basename allowlists to admit one exceptional binary.

This repository contains automation for validation and package dry runs. It
does not grant authority to publish to crates.io, PyPI, or another registry.
