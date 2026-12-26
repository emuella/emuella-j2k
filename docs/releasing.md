# Release preparation

Review [application compatibility](application-api.md#reviewing-changes)
against the previous revision and any published baseline. Include the
affected interfaces, version decisions and migration examples in the release
notes. The [first-release proposal](application-api.md#proposed-first-release-policy)
still needs a decision before publication.

A release candidate must be built from one reviewed commit. Before publishing:

1. Run `sh scripts/check.sh` from the clean candidate checkout and retain its
   reported commit/tree identities. The [canonical gate](../CONTRIBUTING.md#canonical-verification)
   verifies a disposable committed-source export. The public-tree audit accepts only reviewed UTF-8
   source/text formats and named legal files; it rejects unknown suffixes,
   binary content, links, and non-regular files by default.
2. Confirm package versions, included-file lists, licences, notices, and
   third-party provenance.
3. Run `cargo package --workspace --locked`, then run
   `python3 scripts/check-package-contents.py`. The checker applies the same
   fail-closed content policy to every regular member of every completed
   `.crate` archive. Do not add `--no-verify`: Cargo's default verification
   extracts and builds the generated package, checking that it can be built
   from the packaged source rather than the workspace checkout.
   Use a new checkout, at a path where no other commit was packaged. Cargo keeps
   its unpacked copies of our crates by path and version, and would build the
   later commit with the crates of the earlier one.
4. Exercise the packaged libraries in a clean temporary consumer with
   `python3 scripts/use-crates.py`. It unpacks the archives of step 3, and builds
   and runs programs that depend on them, outside the repository and without the
   network. One is the program of [Getting started](getting-started.md).
5. Build, inspect and use the [binary packages](#binary-packages) on Linux and on
   Windows.
6. Preserve artifact hashes, member manifests, binary-member hashes, and
   metadata evidence, then obtain explicit publication authority.

The `emuella-j2k release dry run` workflow does steps 3 to 5 for the revision that
someone starts it on. It has read access alone and no secret, and it publishes
nothing. Its packages stay with the run for seven days.

## Binary packages

| Script | Makes | Uses it to |
| --- | --- | --- |
| `python3 scripts/package-cli.py` | An archive of `emuella-j2k` | Encode, describe and decode pictures |
| `python3 scripts/package-c-library.py` | An archive of the C library | Compile and run the C and C++ consumers |
| `python3 scripts/package-python.py` | A wheel, and the source distribution | Run the binding's tests, and build the source distribution again |

Each builds for the system that it runs on, Linux or Windows. Each leaves the
package and its evidence in `target/release-evidence`, or in the directory that it
is given, and uses the package in a temporary directory outside the repository, in
an environment without the variables of Cargo, Python and `pkg-config`. The last
needs maturin beside the Python that runs it.

There is one wheel for each system, for the
[stable ABI](python-binding.md#versions-of-python). The last script installs and
tests it with the Python that runs the script, or with each that is named after the
directory for the evidence. The dry run names 3.10, 3.11, 3.12, 3.13 and 3.14:

```sh
python3 scripts/package-python.py EVIDENCE_DIRECTORY python3.10 python3.14
```

The scripts themselves need Python 3.11 or later, although the wheel serves 3.10.

The inspectors permit only the declared members, and a compiled one only when its
bytes have the SHA-256 of what the build left. Every file that a `NOTICE` names has
to be in the same package, at the path that it gives.

The archives are `.tar.gz` files on Linux and `.zip` files on Windows. Every one
has the licences, the notices and the inventory of the crates that are compiled in.
`RUST-LIBRARY-NOTICES.html` is the toolchain's own file of notices for the Rust
standard library. The wheel does not have that file yet, which has to be settled
before one is published.

The archive of the C library also has:

- `include/emuella_j2k.h`
- `lib/libemuella_j2k_capi.so` and `.a` on Linux. On Windows,
  `bin/emuella_j2k_capi.dll` with `lib/emuella_j2k_capi.dll.lib` to import it, and
  the static `lib/emuella_j2k_capi.lib`
- `lib/pkgconfig/emuella-j2k-capi.pc`, which describes them wherever the archive is
  unpacked

On Linux, the consumers take their options from `pkg-config`, which has to be
installed. On Windows, the script reads the file itself. Its reader has to agree
with `pkg-config` on Linux.

What a package needs where it is used:

- On Linux, a glibc at least as new as that of the system which built it. The name
  of the wheel tells the version that it needs.
- On Windows, the Visual C++ runtime, which the archives do not contain.
- For the wheel, CPython 3.10 or later, and numpy.

The C API's fixture tests and `generate-native-fixture` example are workspace
development targets backed by the unpublished test-support crate. Its path-only
development dependency is omitted from the normalised C API archive manifest;
Cargo verifies the packaged library, while source-checkout and native consumer
checks exercise those fixtures. Keep that helper unpublished and unversioned in
the C API dev-dependency unless its packaging contract deliberately changes.
The public-tree manifest audit constrains cargo-deny's path wildcard exception
to this exact dependency and unpublished member; every other local dependency
must retain its registered member and explicit version.

The CLI depends on `emuella-jpip-http`, so Cargo can package the CLI only when that
package may be published as well. It therefore has no `publish = false`. Neither has
been published, and that takes the same authority as for every other package.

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
