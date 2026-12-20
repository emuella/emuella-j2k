# Lossy HT spatial-region calibration

Status: historical. The lossy HT spatial-region workspace and the native
partial route, R14 `ht-lossy-partial`, that this record calibrated were
removed in `d5be1ccf197f157e56126f472961ef10a394c2e4` (emuella-j2k#257); the
general Part 1 path serves those requests
([retired bounded routes](decoding-profiles.md#retired-bounded-routes)).

## Question

Can the existing packet-contribution metadata and transform-owned bounded 9/7
machinery reconstruct exact regions from the raw greyscale U16_LE output of
`encode_htj2k_lossy`, while entropy-decoding only whole intersecting code
blocks and never retaining a complete coefficient or output plane?

The probe started from codec revision
`31a32971531895ad6cda5e4da583d410c6e94220`. It began as an internal
calibration and was retained as implementation evidence for the bounded public
partial-decode route. The historical identities below describe the exact
provisional checkpoints; they do not claim that the later deliverable has
landed or passed independent qualification.

The executable calibration checkpoint is
`fb04df168927e689e0a9ea893b4432b28978f0cf`, tree
`750dfea589d6b7e2e5aea19457c357de2f292a0f`. On that exact source, the seven
release-mode `ht_lossy::tests` passed, including the six-cell probe and checked
negative cases. The public-encoder identity test and the existing discard-1/
discard-2 geometry-and-routes test each ran once and passed. Formatting and
diff checks also passed.

## Probe identity

The project-authored input is the deterministic
`ht_lossy_test_support::source(1024, 1024, 16, 1, 1)` U16 greyscale plane.
Its little-endian byte SHA-256 is
`75855d11fddce88d3377bcaeab864905cef5cc724f0059da81271832010c9054`.
The core companion test feeds those planar bytes, a 2048-byte stride and 4.0
bits per pixel through the public `encode_htj2k_lossy` entry point. The
codestream probe uses the same underlying `ht_lossy::encode_planar` operation
and locks the identical raw codestream SHA-256:
`f376f5c04b13c640fec6b80ba52bfb198cc1832d75f6850411ba801e035da597`.

Two full-resolution image-relative half-open regions are used:

- interior: `(137, 211, 43, 35)`;
- bottom-right edge: `(973, 981, 51, 43)`, ending exactly at `(1024, 1024)`.

Both are projected with checked ceiling division at discard 0, 1 and 2. The
oracle is the byte-exact corresponding crop of Emuella's established full or
direct reduced component reconstruction, never another JPEG 2000
implementation or fixture.

## Standards basis

The planning follows ISO/IEC 15444-1:2024 retrieval
`34e5d1639b9f121807e620c001893ca9d2c8f977`: image, tile-component,
resolution and subband geometry in B.1–B.3 (PDF pages 79–82), subband and code-
block partitioning and packet formation in B.5–B.10 (pages 85–90), inverse
quantisation in E.1–E.1.1.2 (pages 129–130), and recursive inverse 9/7
synthesis and boundary extension in F.1–F.3.8.2.1 (pages 132–143).
G.1–G.1.2 (pages 153–154) informs the existing output level shift. Figures
B.1, B.9, F.8 and F.15 and the inverse lifting equations were inspected; no
standards text is reproduced here.

HT cleanup interpretation remains the existing implementation of ISO/IEC
15444-15:2019 retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`: clauses 6.1–6.2 (PDF pages
10–11), 7.6 (page 30), A.1–A.3 (page 35) and B.1–B.3 (pages 40–41).

The finite four-sample transform halo is an engineering use of the existing
`plan_window_synthesis` contract. Cropping that conservative reconstruction to
byte equality with established Emuella output is a product claim proved by the
probe, not a claim quoted from the standard.

## Observed result

All six comparisons are byte-exact. Complete parsing retains 256 contribution
records, but only the following whole intersecting contribution rectangles
reach HT decode. Workspace ceilings include compact and synthesis f32 values,
one maximum 64×64 i32 block, the largest selected segment, exact U16 output and
a conservative checked ceiling for per-call HT entropy scratch derived from
the selected maximum block layout and segment length. The bounded route uses
the project-authored caller-owned direct cleanup boundary; no private
accelerated-backend representation participates in this accounting.

| Region | Discard | Output | Selected blocks | Selected block coefficients | Compact coefficients | Synthesis ceiling samples | Workspace ceiling bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| interior | 0 | 43×35 | 11 | 45,056 | 4,364 | 5,366 | 699,907 |
| edge | 0 | 51×43 | 7 | 28,672 | 3,632 | 7,158 | 708,298 |
| interior | 1 | 21×17 | 8 | 32,768 | 1,292 | 1,504 | 664,826 |
| edge | 1 | 25×21 | 4 | 16,384 | 1,020 | 1,868 | 666,179 |
| interior | 2 | 10×9 | 1 | 4,096 | 90 | 182 | 651,626 |
| edge | 2 | 12×10 | 1 | 4,096 | 120 | 242 | 652,165 |

The test locks these figures and confirms every selected block intersects its
required subband rectangle. The region workspace has no complete reduced
coefficient plane or full-transform scratch field. No compact coefficient band,
synthesis workspace or output reaches 1,048,576 samples.

## Decision and limitations

**RETAIN.** Existing packet metadata, the current HT doubled-half-step
normalisation/dequantisation, and transform-owned bounded 9/7 synthesis are
sufficient for the selected encoder envelope without material redesign.

The original six-cell result covered one deterministic input, rate, interior
region and edge region. It was not itself the public admission matrix. Later
codec-owned focused tests add caller-buffer atomicity, reusable workspace
behaviour, malformed selected entropy, representative successful rates and
patterns, one-pixel and strip geometry, full-image requests and explicit
excluded-profile neighbours. This record remains the detailed mechanism and
accounting evidence rather than a landing or general-conformance claim.

The retained seam has one executor for zero, one or two discarded resolution
levels; the candidate public route now owns its narrow admission and staged
publication. The discard-two increment started from codec
revision `c7615fa5fcefb9dda5af25a999d4252a8f788fc1`. At both discard 1 and 2,
eighteen full-resolution half-open regions with valid projections use checked
ceiling geometry and match exact crops of the established direct reduced
reconstruction. The matrix covers a full odd non-power-of-two image, all
corners and edges, retained one-pixel and strip results, odd origins and
dimensions, 64-sample block boundaries and crossings, and transform
boundaries. Three representative successful pattern/rate pairs at each discard
also match byte-for-byte.

The unchanged 1024×1024 calibration codestream hash above additionally locks
the following discard-two full and region-dependent results. Both retain
resolution zero, the exact required lowest LL rectangle and whole intersecting
blocks, with no 9/7 synthesis levels.

| Full-resolution request | Projected output | Selected blocks | Compact LL samples | Synthesis ceiling samples | Workspace ceiling bytes |
|---|---:|---:|---:|---:|---:|
| 1024×1024 full image | 256×256 | 16/256 | 65,536 | 131,074 | 1,829,688 |
| `(256, 256, 256, 256)` | 64×64 | 1/256 | 4,096 | 8,194 | 723,733 |

One workspace successfully alternates full-resolution, discard-1 and
discard-2 requests while regions shrink, grow and relocate. Tests mechanically
retain only the required LL/HL/LH/HH windows and whole selected blocks,
entropy-decode only those selected blocks, enforce the checked deterministic
workspace ceiling before reconstruction, and use no complete reduced
coefficient plane or full-transform scratch in the retained region workspace.
Empty requests and
empty discard-two projections, out-of-bounds and overflowing geometry, discard
above two, truncated packets, corrupted selected HT payload, malformed selected
contribution metadata and a one-byte-short workspace limit all fail without
returning output.

The discard-two release-mode codec run passed 15/15 focused
`ht_lossy::tests`, including the unchanged six-cell hashes and accounting above
and the new two-cell large-geometry accounting. The release-mode core lossy
matrix passed 8/8, including public partial-request closure and both established
reduced routes; the irreversible odd-plane transform test passed 1/1. Release
clippy for all codestream targets, formatting and diff checks passed. Those
checkpoint results remain provisional evidence rather than a landing claim.

The retained candidate now routes the calibrated full/discard-1/discard-2
executor through public shape, component-descriptor, owned, reusable-workspace
and padded caller-buffer APIs for the exact raw U16_LE profile. Public tests use
only exact crops of Emuella's established full or reduced decode as the oracle,
exercise deterministic active-use exhaustion and recovery, and preserve every
caller byte on failure. The next safe action is canonical clean-source
verification and independent exact-head review; this record makes no advance
claim about either result or landing.
