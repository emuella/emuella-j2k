# Third-party notices and provenance

This package is project-authored and licensed under Apache-2.0. It contains no
OpenJPH-derived source.

## Removed-item history

### Removed OpenJPH-derived 32-bit cleanup representation and transfer

Former package file: `src/openjph_transfer.rs`

Upstream project: `https://github.com/aous72/OpenJPH`

Pinned upstream commit: `2d0a033a135fb58dab87ea9551db8870e5b68548`

Upstream files the removed file derived from:

- `src/core/coding/ojph_block_decoder32.cpp`, SHA-256
  `6cc2ef065143c4fdc2e285010b5ebd51d082be695b7272b1d29af33b412abb49`;
- `src/core/codestream/ojph_codestream_gen.cpp`, SHA-256
  `7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9`.

The file held the 32-bit cleanup bitplane bound and reversible sign-magnitude
code-block transfer used by the retired native HTJ2K decode routes. Approved
maintainer decision 34 removed it once nothing used it. Its reversible
quantisation check is now a project-authored predicate over the parsed QCD
marker segment.

### Narrowed licence declaration

Approved maintainer decision 35 then narrowed the package's declaration from
`Apache-2.0 AND BSD-2-Clause` to `Apache-2.0`, and removed its BSD 2-Clause
licence file and the OpenJPH entry of its `NOTICE`, because no file of the
package derives from OpenJPH. No retained file derives from
`src/core/codestream/ojph_codestream_gen.cpp`; it is recorded here and in the
repository's removed-item history only. The OpenJPH-derived files that remain
in other packages, and their pinned commit, are unchanged; the repository's
`THIRD_PARTY.md` records them.
