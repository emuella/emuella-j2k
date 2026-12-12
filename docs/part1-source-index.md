# Reusable Part 1 source headers

`Part1SourceIndex<S>` owns an immutable positioned source and a validated header
index. The codestream crate owns indexing, retained marker ranges and physical
payload spans. Core and the public facade expose `new`, `inspect`, `prepare`,
`source`, `header_bytes` and `tile_part_count` with the existing application
errors, component descriptors and prepared decode type. The one-shot source
APIs and the original C constructor remain available with their previous behaviour.

Construction makes one complete header traversal, reconciles the SOT sequence
with any TLM and terminal EOC using the existing scanner, and validates effective
main/tile header state. It stores marker bytes and tile-part metadata, not
compressed packet bodies or image pixels. Index construction is structural
inspection, not a claim that every packet or decode request is supported.
The existing profile, packet and reconstruction validators still admit each
request. An index reads all tile headers during construction, so a malformed
header in an initially unrequested tile fails construction.

Preparation checks the request against the index's general Part 1 admission
and describes its output; it reads no packet data. Execution decodes the
request on the [general Part 1 path](general-part1-decode.md) through the
index's shared decoder, which reads only the selected tiles' payloads through
the same source. Main headers and unrelated tile headers are not reread or
reparsed. Different windows reuse the same index and the tile plans and decode
storage its decoder keeps; decoded pixels are not cached. Damaged packet data
and source read errors in the selected payloads are therefore reported by
execution, which leaves the caller's storage unwritten. Source bytes and length
must remain stable for the whole index lifetime. A prepared plan borrows the
index and cannot outlive its source binding.

`SourceDecoder<S>` reuses this scanner in a general mode for the
[general Part 1 path](general-part1-decode.md#open-once-source-cancellation-and-threading):
it admits a final tile-part whose Psot is zero when it runs to the EOC that
ends the source, and omits the strict-native origin checks. The index is
built on the same general scan, followed by the general admission and the
Part 1 inspection, so a codestream the general path refuses is refused when
the index is built. The index keeps bounded tile plans between the requests
it prepares; their coefficient planes and scratch are kept in the
`Part1DecodeWorkspace` each execution is given.

## Resource and failure contract

Construction enforces all three caller-selected ceilings before the corresponding
retained structure grows. Rust `new` defaults to 16 MiB of compact marker bytes,
65,536 markers and 65,536 tile parts; `new_with_limits` accepts an explicit
`Part1SourceIndexLimits`. The byte ceiling excludes metadata and allocator overhead. Stored metadata
is linear in marker, component and tile-part counts, with per-tile marker ranges
and payload spans in bounded maps. The complete tile sequence and rectangle
catalogue are retained; without TLM, a second metadata-only tile-state vector
preserves the existing complete-coverage validator contract. The SIZ grid is
preflighted against the part budget and existing tile-identifier range before
rectangle allocation. Each framed TLM segment's aggregate declaration count is
checked against the remaining part budget before its records expand into a
metadata vector. This includes declarations without corresponding SOT bytes;
observed-part limits alone would not bound that temporary allocation. The legacy
scanner applies neither of these new indexed resource ceilings. No allocation
is proportional to full-image pixel count. Exceeding an index ceiling is reported
as unsupported input, including through the C ABI.

Per request, the general path plans the selected tiles from the retained
markers and payload positions, within those construction bounds. Geometry
selection still performs work proportional to total tile count. This implementation removes repeated source
header traversal; it does not promise constant-time regional preparation or
constant metadata memory as tile count grows. Existing selected-output,
coefficient, packet and reconstruction bounds remain in force.

Source I/O failures preserve logical offsets, requested lengths and available
bytes, with index construction identified in the diagnostic. Malformed header
and sequence errors retain parser classification. Failed construction returns
no partial index. Packet or execution failure does not modify the retained
index. Later requests can retry transient source failures, provided the bytes
remain immutable.

## C ABI integration

The additive `emuella_j2k_decoder_create_indexed` constructor requires an explicit
`EmuellaJ2kSourceIndexOptionsV0` with positive `max_header_bytes`, `max_markers`
and `max_tile_parts`. It creates and retains its first successful index lazily on
inspection or decode. Creation validates the copied descriptors and limits but
does not read the source. Indexed operation fails when any ceiling is exceeded;
it never falls back to repeated header traversal.

The original `emuella_j2k_decoder_create` retains its one-shot source semantics
and prior admission, including sources exceeding the new index's default limits.
These are distinct modes: only the explicit indexed constructor promises reuse.
The experimental application probe selects 16 MiB, 65,536 markers and 65,536 tile
parts explicitly; other callers choose limits appropriate to their resource
budget. These ceilings can exclude otherwise admitted inputs, for example a
large collection of COM segments or more markers than the selected cap. This
is explicit indexed-mode admission, not a change to the legacy constructor.

A construction-only mutex prevents duplicate concurrent builds; failed builds
publish nothing and can be retried. Once published, immutable metadata serves
concurrent operations with distinct workspaces. The construction lock is not
held during decode. Existing C symbols and structures retain their layout and contract. The new
constructor and options structure preserve the source callback lifetime rules.
Inspection after construction needs no further callback reads.

This index is for raw Part 1 positioned sources, including an application-owned
NITF image-segment subrange. It adds no container parser, HTTP access, whole-image
pixel cache or change to the separate HT viewing index.

## Calibration and regression evidence

The project-authored probe lives in
`crates/emuella-j2k-test-support/tests/part1_source_index.rs`. Its fixture is an
arithmetic U8 plane encoded by Emuella with two reversible levels and 32×32
tiles. Its initial implementation base is
`3afcfabb24282645c3e101ab3495810d28212dfd`; the delivery pull request records the
exact verified revision containing this index and its tests. No external codec
source, fixture bytes or protected material is required by these probes.

For the 137×73, 15-tile image, the first window is `(3, 5, 9, 7)` in tile zero
and the second is `(101, 39, 9, 7)` in tile eight. After construction, a source
guard rejects every read outside the selected tile payload. Both indexed
requests pass and match the arithmetic pixels, including caller-buffer padding.
The same guard rejects the one-shot route at logical byte zero. Construction
reads no compressed bodies; repeated inspection performs no reads.

| Header organisation | Construction read operations | Retained marker bytes | First window reads / bytes | Second window reads / bytes |
| --- | ---: | ---: | ---: | ---: |
| TLM | 90 | 379 | 8 / 1,414 | 8 / 1,273 |
| Psot, no TLM | 102 | 283 | 8 / 1,414 | 8 / 1,273 |

The opt-in optimised calibration alternates the two windows 21 times. One local
run measured the following medians; timings are observations, not performance
thresholds. Each window retained exactly eight payload/codeword read operations
at both sizes.

| Tiles | Retained marker bytes | Construction | In-memory selection/bookkeeping | Complete preparation |
| ---: | ---: | ---: | ---: | ---: |
| 15 | 283 | 18.9 µs | 0.22 µs | 6.17 µs |
| 1,024 | 14,409 | 452 µs | 1.89 µs | 449 µs |

The complete preparation increase exposes the remaining global geometry and
profile-validation cost. These small authored probes establish the mechanism;
large application inputs still require their own memory and latency calibration.
Retain this design for source-read reuse, without claiming that it removes all
work proportional to the image's tile catalogue.

Ordinary regressions additionally compare full, cross-tile and admitted reduced
requests against one-shot decode; verify full pixels independently; reject
malformed EOC and over-budget construction; preserve source-range diagnostics;
and recover after source I/O failure. C ABI tests cover explicit option
validation, separate legacy admission, lazy index retention,
failed-build retry, metadata-only reinspection, new windows and existing MCT,
precision, panic, failure-atomicity and natural `Send`/`Sync` checks.

Construction-budget repair regressions use header-only sources whose SOT bodies
are deliberately unavailable. The largest probe contains 64 TLM segments with
20,000 entries each: a 1,280,000-entry declaration under a 4 MiB header budget,
128-marker ceiling and one-part ceiling. It now returns the index-budget error
before record expansion or any attempted SOT-body read. A two-segment probe
checks cumulative accounting. Malformed TLM framing, an invalid zero tile extent,
and a grid whose tile-count product exceeds u32 are rejected before rectangle
expansion or later source reads. Small legacy probes still reach the unavailable
SOT body, proving the one-shot route keeps its prior admission. This repair
addresses the pre-SOT allocation gap found during independent review of
`33a29edc14ed3843aa020e4eabfea4f2551ed16c`.

Focused commands:

```sh
cargo test -p emuella-j2k-test-support --test part1_source_index
cargo test -p emuella-j2k-codestream part1_source_index_tests
cargo test -p emuella-j2k-capi --lib
cargo test -p emuella-j2k-test-support --release --test part1_source_index \
  index_geometry_scaling_calibration -- --ignored --nocapture
```
