# General encoding

`emuella_j2k_codestream::general_encode` writes raw JPEG 2000 codestreams by
construct: the caller describes the image and how to code it, and the encoder
writes that structure or refuses it with a typed error. It is the encoding
counterpart of the [general Part 1 decode path](general-part1-decode.md).

It is staged. This document records the design for the whole encoder and what
each stage admits. The first stage is implemented: one tile, one quality
layer, the reversible 5-3 transform and classic code-blocks. The module is a
lower-level API of the codestream crate; the `emuella-j2k` facade does not
offer it yet.

Clauses and pages are those of ISO/IEC 15444-1:2024, PDF pages, retrieval
revision `34e5d1639b9f121807e620c001893ca9d2c8f977`.

## Place beside the existing encoders

The [encoders the facade offers](supported-profiles.md#i-want-to-encode-an-image)
are separate bounded profiles, some with their own admission, limits and
performance evidence. They keep their code, their output bytes and their
place: no request is rerouted to the general encoder, and the general encoder
shares nothing with them above the transform and Tier-1 crates.

`general_part1_fixture`, the test-only synthetic encoder that checks the
decoder, also stays separate. The general encoder has its own geometry, tag
trees, packet headers and markers, written from the standard, so that neither
encoder can hide a misreading in the other and the decoder keeps a check that
does not come from production code.

| File | Content |
|---|---|
| `general_encode.rs` | Parameters, admission, packet order, tile coding, markers |
| `general_encode/geometry.rs` | Annex B rectangles, precincts and code-blocks on absolute coordinates |
| `general_encode/packet.rs` | Packet headers: bit stuffing, tag trees and codes |

The reversible transforms come from `emuella-j2k-transform`, in their checked
form, and the code-block encoder from `emuella-j2k-tier1`.

## Parameter model

An image is a reference grid and a list of components
(`GeneralEncodeImage`, `GeneralEncodeComponent`). Each component has its own
precision, signedness and sampling separations, and a plane of its own
samples: little-endian, `ceil(precision / 8)` bytes each, sign-extended when
signed, with a row stride. That is the form in which the decoder returns
native planes, so what is decoded can be encoded again without conversion.

`GeneralEncodeOptions` says how to code the image. Its fields are codestream
parameters, not presets: decomposition levels, code-block exponents,
progression and component transform. Everything the options do not say is
fixed and documented rather than exposed as an option with one legal value.
Every type is `#[non_exhaustive]` and built from a constructor or `Default`
and `with_` methods, so a stage adds fields without breaking callers.

Later stages add to this model along these lines:

- **Per image**: grid and tile origins, tile size, progression order changes,
  marker choices, and the coding technology (classic, HT or mixed).
- **Per component**: quantisation, which is already chosen and signalled for
  each component.
- **Per resolution level**: precinct exponents. The geometry module asks for
  them by resolution level, and today answers with the maximum.
- **Quality layers, rate control and region of interest** divide or reorder
  coding passes that the encoder has already produced. They attach between
  tile coding and packet writing, where each code-block's passes, length and
  bytes are held apart from the packets. The tag-tree writer already takes a
  layer threshold.

## What the first stage writes

| Parameter | Admitted |
|---|---|
| Image | Any extent up to 2^32 - 1 on each axis, origin at zero, one tile |
| Components | 1 to 16384, each with its own precision, sign and sampling |
| Precision | 1 to 27 bits, signed or unsigned |
| Sampling | Separations 1 to 255 on each axis |
| Transform | Reversible 5-3, 0 to 32 decompositions |
| Component transform | None, or the reversible one on components 0 to 2, which must share sampling and precision (G.2, page 154) |
| Code-blocks | Every size of A.6.1: exponents 2 to 10, sum at most 12; style 0 |
| Progression | All five; RPCL and PCRL only when every separation is a power of two (B.12.1.3 and B.12.1.4, page 97) |
| Precincts | Maximum size, 2^15, so a resolution level longer than 32768 samples has several |
| Layers | One |

The codestream is SOC, SIZ, COD, QCD, a QCC for each component whose
quantisation differs from component 0's, one tile-part and EOC. `Rsiz` is
zero. A packet none of whose code-blocks holds a non-zero coefficient is
written as an empty one.

### Exponents and guard bits

The exponents follow equation E-10 (page 131): the component's precision, one
more for the two difference components of the reversible component transform,
plus the sub-band's gain. Two guard bits then hold any input. The 5-3
filters' worst-case gains tend to 1.72 for the low-pass and 2.87 for the
high-pass chain, so no coefficient of an `R`-bit component exceeds 2.96, 4.94
or 8.24 times `2^(R - 1)` in LL, HL or LH, and HH, against capacities of 4, 8
and 16. A test measures those gains from the transform itself.

The decoder's Tier-1 store holds 30 magnitude bit-planes, and the encoder
declares no more. With two guard bits that admits 27 bits, or 26 under the
component transform, whose difference components need one more. At 27 bits
with the transform those two components are written with one guard bit, which
all but the extremes of their range fit. An image that does not fit is
refused as `MagnitudeOverflow` once its coefficients are known, and encodes
without the transform. Wider precision needs wider Tier-1 storage and is not
planned here.

### Refusals

| Error | Cause |
|---|---|
| `InvalidParameter` | A value or combination outside the table above, or a plane shorter than its component; names the parameter and component |
| `LimitExceeded` | More than 2^22 packets, or 2^20 code-blocks in a sub-band |
| `SampleOutOfRange` | A sample that its declared precision cannot hold; names its place |
| `MagnitudeOverflow` | As above |
| `AllocationFailed`, `SizeOverflow` | Storage that cannot be had, or a tile-part over 2^32 - 1 bytes |
| `Internal` | A failed invariant; no input is meant to reach it |

Samples are never clamped or masked: a value outside the declared precision is
an error in the caller's description, and would not round trip.

## Limits and storage

All parameters, plane sizes and counts are checked before any working storage
is reserved. The two counted limits are the decoder's own, so whatever the
encoder writes the decoder admits, at least region by region: a whole-image
decode has its own [sample limits](general-part1-decode.md#limits).

Working storage is proportional to the samples the caller already holds: four
bytes a sample of the component being coded, or of three components together
under the component transform, a record for each code-block and packet, and the
coded data once besides the output. Coefficients, tables and output are
reserved fallibly.

The public stage adds caller-set limits on working and output bytes, checked
from the image description before allocation, in the manner of
`LosslessEncodeLimits`.

## Threading

The first stage runs on the calling thread. The design fixes the output
independently of threads: code-blocks are coded alone, from coefficients that
are complete before coding starts, and are stored in component, resolution,
precinct, sub-band and raster order whatever the progression. Workers can
therefore code ranges of them into their own buffers, joined in that order.
The thread budget and a stop flag, as the decoder has them, come with the
public stage. A thread count never changes the output.

## Intended public API

The facade will offer the encoder as additional types and functions; no
existing item changes. The shape intended, subject to what the stages before
it teach:

- an image view over caller-owned planes with per-component sampling and
  `SampleFormat`, accepting either byte order, and interleaved input;
- `non_exhaustive` options that hold the codestream parameters above;
- an owned-output function, one that writes into caller storage, and a
  requirements query that needs no samples;
- execution options for threads, limits and cancellation;
- errors mapped to `J2kError` by kind: a parameter to `InvalidParameter`, a
  limit or a sample to their own structured kinds.

Containers stay outside: a raw codestream is what the encoder returns, and
wrapping it is the container crate's work.

## Testing

A round trip through our own decoder shows that the two agree, not that
either is right, so the encoder is checked in layers.

- **Against the text.** Geometry, tag trees, pass and length codes, bit
  stuffing, a whole packet header, main-header fields and the packet order of
  each progression are compared with values worked out by hand from the
  clauses, with inputs of our own.
- **Round trips.** `crates/emuella-j2k-test-support/tests/general_encode.rs`
  encodes and decodes through the public `decode`, comparing every sample:
  every precision, sign and component transform over noise, full-scale
  alternation and smooth content; 0 to 32 decompositions; all 45 code-block
  sizes; all progressions over mixed sampling, precision and sign; every image
  of up to nine by nine samples; component counts to 16384; and images long
  enough for several precincts.
- **Extremes.** Images built from the signs of the filters' responses reach
  the worst-case coefficients at 25 to 27 bits. They round trip, or are
  refused as described above.
- **Refusals.** Each error has a test at its boundary.
- **Independent readers.** Other decoders read the output as black boxes in
  local runs. They set no expected value, and only summaries are recorded. In
  the first stage OpenJPEG 2.5 decoded 300 randomly parameterised codestreams,
  of up to four components and 24 bits, to the input samples.

## Stages

| Stage | Adds |
|---|---|
| 1 | One tile, one layer, reversible 5-3, classic code-blocks (implemented) |
| 2 | Irreversible 9-7 and its component transform; derived and expounded quantisation with caller-set steps; guard bits 0 to 7 |
| 3 | Image and tile origins, tile grids, precincts, tile-parts by resolution or component |
| 4 | Progression order changes, SOP, EPH, COM, TLM, PLT, PPM and PPT |
| 5 | Every classic code-block style, with its terminations |
| 6 | HT code-blocks with cleanup and refinement passes, CAP and Rsiz |
| 7 | Mixed classic and HT code-blocks |
| 8 | The facade API, limits, cancellation, threads and a round-trip fuzz target |
| 9 | Hardening, a wider black-box matrix, and time and memory beside the bounded profiles |

Quality layers, rate and distortion targets, region of interest and cinema
profiles, container output and Part 2 are separate work on top of these.
