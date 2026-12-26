# Comparing HT and classic code-blocks

Run [the offline controls](../scripts/test-qualify-ht.py) with
`python3 scripts/test-qualify-ht.py`. For a live comparison, follow the
[probe setup and provenance rules](interop-probes.md). The
[optional script](../scripts/qualify_ht.py) uses the native JPEG 2000 decoder
of FFmpeg, OpenJPEG's `opj_compress` and `opj_decompress` and OpenJPH's
`ojph_compress` and `ojph_expand`, all from `/usr/bin`. Use trusted, authorised
builds only. Choose a fresh destination under an existing private directory.

```sh
ulimit -c 0
export TMPDIR=/path/to/private CARGO_TARGET_DIR=/path/to/private/target
python3 scripts/qualify_ht.py "$TMPDIR/ht"
```

Inspect `ht/report.json`. A completed run records differences and refusals too.
`no-decode` means a non-zero exit. Its cause needs separate investigation.
A row with Emuella on both sides is a self-check. OpenJPEG and OpenJPH
count together for HT block independence, as explained in
[the wider survey](general-encode.md#what-agreement-shows). These observations
use FFmpeg n9.0.2, OpenJPEG 2.5.4 and OpenJPH 0.32.0.

## Reversible capacity

The [earlier 14-image comparison](general-encode.md#the-older-ht-encoder-without-a-rate-target)
found that a black image could decode exactly even with every plane in use.
To separate the effects, use constant unsigned 8-bit images at 128 plus the
signed value below. At zero levels, 2 × 2 samples give a single cleanup
block. At one level, 4 × 4 samples give the same 2 × 2 LL block with empty
detail bands. The script verifies identical cleanup bytes for each value
across both depths and all three choices of signalling.

The general encoder supplies a fresh packet header and CAP for each capacity
with zero or one guard bit. The probe then moves one or two bits from every
reversible QCD exponent to the guard count, leaving each band's
`M = exponent + guard bits − 1` unchanged. For this first cleanup without
placeholders, the packet's `S_skip` is `M − 1`, independently of the sample
magnitudes. See [exponents and guard bits](general-encode.md#exponents-and-guard-bits)
and ISO/IEC 15444-15:2019, 7.6 and B.3, PDF pages 30 and 41.

| LL exponent, guard bits | M | FFmpeg exact at each depth, raw and JPH |
| --- | --- | --- |
| 7, 1 | 7 | −63 and −64 |
| 6, 2 | 7 | −63 and −64 |
| 7, 2 | 8 | −63, −64, −65 and +65 |

FFmpeg with `-f j2k_pipe -c:v jpeg2000` returned the wrong samples with
diagnostics in 8 of 24 cases per format. The split alone did not explain it.
The two magnitudes 64 and 65 both occupy seven bits. The difference already
appears without a wavelet transform. On the six −65 cases, automatic input
detection gave the same raw results and failed to open all six JPH files.
Emuella, OpenJPEG and OpenJPH read all 24 raw streams exactly. These edits
are confined to probe inputs. Neither encoder's byte policy changes.

## Packet and sample controls

- A 39 × 35 texture uses the low byte of `37*x + 71*y + 13*x*y`. At origin
  (15, 0) with one level, changing LRCP to PCRL permutes the same 39 packets
  under 8 × 8 precincts. Compare also PCRL with default precincts. All tested
  readers recovered these classic and HT cases exactly. This example does
  not explain all position-order differences in the wider survey.
- At zero levels, a 12 × 13 region at (2, 3) changes RGN and the coded
  payload. OpenJPEG and FFmpeg read it exactly for classic blocks. With HT,
  OpenJPEG and OpenJPH reported unsupported region coding and FFmpeg reported
  a precision limitation and returned different samples.
- For 32 × 4 with 4 × 4 blocks and precincts, seven mixed packet bodies
  matched only the HT control and one matched only classic with segmentation
  symbols. FFmpeg read the mixed result exactly. Neither other reader decoded it.
- One block, two layers. Replace samples 127 and 129 by 128 to keep the
  refinement case distinct. Both packets contribute bytes, their pass counts
  distinguish refinement from a new set, and the first layer alone gives a
  non-constant, incomplete picture. FFmpeg read the split set exactly and
  refused multiple sets. OpenJPH accepts one layer only. OpenJPEG refused
  both with EPH. Without EPH and with the same contributions, it still refused
  the split set. For multiple sets its full decode matched Emuella's first
  layer exactly, with a peak difference of 63 from the source. Compare the
  samples after the first newline in `sets-no-eph-j2k-openjpeg_0.pgx` and
  `sets-j2k-emuella-first.pgx` to check that observation.
- Emuella recovered OpenJPEG's signed 12-bit raw input and OpenJPH's unsigned
  8-bit PGM input exactly from CPRL streams with explicit 8 × 8 precincts.
  OpenJPEG recovered Emuella's signed 12-bit classic and HT samples exactly
  in PGX. No signed comparison is claimed through a display or YUV conversion.

## Irreversible measurements

Compare three full-size components at one 9–7 level with explicit steps and
no component transform. Every five samples start with the two endpoints of the
range. Emuella's PGX is compared with the source. Other outputs are
compared with Emuella, as integers without rescaling or additional rounding.
These peak and mean squared errors have no pass threshold.

With 16 bits throughout, OpenJPH's raw little-endian output differed by at
most one. With 17 bits in the middle, the same output layout still used two
bytes per sample. This cannot measure the middle component at native precision.
For components 0 and 2 respectively, the absolute peak was 65,535 and MSE
was 103,831,205.44 and 69,220,803.63. All 33 and 22 differences above one
were 65,535 in Emuella and zero in the raw output. Reversing byte order or
shifting by a byte, sample or row gave many more differences above one on
the overlapping samples. OpenJPEG PGX differed from Emuella by at most
three on both outer components. The observation does not locate the fault
within decoding or output conversion.
