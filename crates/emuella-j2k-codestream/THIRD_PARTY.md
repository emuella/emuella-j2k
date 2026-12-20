# Third-party notices and provenance

This package is project-authored and licensed under Apache-2.0. It no longer
contains OpenJPH-derived source.

## Removed OpenJPH-derived 32-bit cleanup representation and transfer

Former package file: `src/openjph_transfer.rs`

Upstream project: `https://github.com/aous72/OpenJPH`

Pinned upstream commit: `2d0a033a135fb58dab87ea9551db8870e5b68548`

Upstream files:

- `src/core/coding/ojph_block_decoder32.cpp`, SHA-256
  `6cc2ef065143c4fdc2e285010b5ebd51d082be695b7272b1d29af33b412abb49`;
- `src/core/codestream/ojph_codestream_gen.cpp`, SHA-256
  `7a0a33d9cc5f9d52404ba4be3104c1c6a4b28d9f7e267e889d58450ba40afeb9`.

The file held the 32-bit cleanup bitplane bound and reversible sign-magnitude
code-block transfer used by the retired native HTJ2K decode routes. Approved
maintainer decision 34 removed it once nothing used it. Its reversible
quantisation check is now a project-authored predicate over the parsed QCD
marker segment.

The package keeps its `Apache-2.0 AND BSD-2-Clause` declaration and the
BSD 2-Clause text and applicable notices in `LICENSE-BSD-2-CLAUSE`; narrowing
the declaration is a licence change outside this removal.
