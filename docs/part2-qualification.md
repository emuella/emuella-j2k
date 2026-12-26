# Checking Part 2 with independent readers and writers

[The optional probe](../scripts/qualify_part2.py) checks small, synthetic raw
codestreams. Each comparison is one case, one direction and one program.
The scope is the specific extension and settings selected in each case.
There is no general conformance or quality claim.

## Repeat the comparison

Follow the [verified build and private output instructions](interop-probes.md).
Choose the programs you have permission to run. Every external option is
optional and takes the absolute path of a trusted executable and its installed
version. Supply versions from package or build records. The report labels
them as supplied and separately records executable and library digests.
For example, with the programs and versions below installed and a fresh
output path outside the checkout, run

```sh
python3 -B scripts/qualify_part2.py "$TMPDIR/part2" \
  --opj-compress /usr/bin/opj_compress 2.5.4 \
  --opj-decompress /usr/bin/opj_decompress 2.5.4 \
  --ojph-compress /usr/bin/ojph_compress 0.32.0 \
  --ojph-expand /usr/bin/ojph_expand 0.32.0 \
  --ffmpeg /usr/bin/ffmpeg n9.0.2
```

`python3 -B scripts/test-qualify-part2.py` checks the comparators and
controls without external programs. Keep the output private, including peer
images and codestreams. Use only a complete `report.json`. Its rows distinguish
direct Emuella output, authored header variants and external encoders.
An Emuella self-check on any of the 40 cases carries no independent credit.
Absent tools and excluded routes remain visible. An unexplained command
failure or unusable output is inconclusive. An unavailable signed output route
does not test how the program would handle signed components internally.

## Images and controls

Every plane has 19 columns, 13 rows and unit sampling from the origin.
The starting unsigned value is `(37*x + 71*y + 13*x*y) mod 256`. The other
planes use its complement and its bitwise exclusive OR with 87. The generator
also constructs signed patterns with both extrema and their neighbours.
Each case has source PGX files, an `input.j2c` and one `expected_N.pgx` per
plane. Expected planes are the source for encodes and calculated answers for
decoder-only extensions. The probe checks the SIZ fields, selected markers,
component and tile overrides, then every sample in plane order, including
precision, sign, dimensions and byte extent. It rejects missing and extra
components. Marker inspection stops at SOD.

| Feature | Distinguishing operation and control |
| --- | --- |
| [Component stages](part2-component-transforms.md) | Two non-commuting permutations and offsets, then reversed MCO as a control. For reversible dependency and wavelet stages, the probe adds its own CBD, MCT, MCC and MCO to ordinary packets and computes the three output planes independently. It checks for the unmodified planes and for substitution of the Part 1 RCT. |
| [Point transforms](part2-point-transforms.md) | Remove NLT and its declaration. Check the mapped negative integers separately, also through the peer for signed OpenJPH output. Gamma and table results are measured against the source. Signed gamma remains [unresolved](part2-point-transforms.md#readings-of-the-text). |
| [Offsets and quantisers](part2-offsets-and-deadzones.md) | Replace the offset of 112 with 128. Replace extended deadzone and [trellis](part2-trellis-quantisation.md) styles with ordinary expounded steps and withdraw their Part 2 declarations in Rsiz. Agreement with the latter can reflect approximate reconstruction. |
| [Visual masking](part2-visual-masking.md) and [precinct quantisation](part2-precinct-quantisation.md) | Authored header changes to zero-level packet data with unit steps. In one case a point-wise mask squares magnitudes, with no neighbour bits retained. In the other, two precincts have step 1.5, with a component override of 1.25 on the second. Compare with the unmodified stream. |
| [Decomposition](part2-arbitrary-decomposition.md) | Component 1 has a horizontal split selected by COC. Test compact DFS and a separately authored, unambiguous wide index 1. Change the axis as a control. For ADS, test two levels of splitting with implicit and explicit sub-level structure, then disable the further splits. |
| [Kernels](part2-symmetric-kernels.md) | Substitute the default kernel. Compare equivalent 8- and 16-bit lifting parameters in HT. For two accepted HT forms, also swap the two ATK steps in isolation as a diagnostic. The altered order can break normalisation and cannot qualify a stream. |
| [Bypass](part2-block-coder.md) | Move the start from the second to the fourth bit-plane on unchanged packets. In the HT case only component 1 uses classic bypass. Also encode a mixed baseline without the earlier start. |

The probe verifies identical packet data across the DFS widths, ADS
representations and equivalent integer kernels. Some negative controls
invalidate the packet interpretation. A refusal of such a control has no
sample result. The scalar quantisation controls must decode with matching
packet data and different sample values. A reader matching an alternative
reconstruction is marked `matches-control` even when the reader produced
an image of the right size.
Only exact reversible samples can earn `exact`. Each plane has a mismatch
count, absolute peak and mean squared error. Irreversible results have no
pass threshold. For the two decoder-only quantisation examples the calculated
reference uses midpoint reconstruction and nearest-integer rounding with
ties to even, one possible choice.

## Observations on the builds above

The initial comparison used the Linux x86-64 CLI built from
`6fb9a44b34a17be61a683475b893cb9817ca5ef3`.

OpenJPEG outputs PGX. OpenJPH uses PGM, PPM or little-endian grey PFM.
Here PFM carries *bit patterns*. Keep the signed 8 or 16 high bits of each
32-bit word, check that all remaining bits are zero and reverse the row order.
This is a reversible integer representation. No floating point conversion or
display scaling is involved. FFmpeg uses its native `jpeg2000` decoder with
the `j2k_pipe` demuxer and automatic pixel format conversion disabled.

* OpenJPH and Emuella exchanged one-level reversible HT sign-magnitude data
  in both directions at both depths. All 247 values matched in each exchange.
  Removing NLT changed 123 samples in each case. OpenJPEG returned the
  pre-NLT values. On the separate irreversible eight-bit case OpenJPH and
  Emuella differed at one sample, by 255, also with NLT removed. This
  locates a range difference before the point transform.
* OpenJPH returned all 741 samples for the wide COC-selected HT DFS variant.
  It refused the compact output. The [DFS policy](part2-signalling.md#dfs-index-width)
  remains unchanged. A wide variant tests the readers only.
* OpenJPH's HT results on the 16-bit reversible and floating point ATK cases
  had peak differences of 237 and 236 respectively. Reversing the step
  records alone gave peak zero for both. G.2.2.2 specifies descending step
  indices. These diagnostic matches give no reason to change the writer.
* OpenJPEG's custom matrix request emitted no Part 2 stages. On the authored
  dependency and wavelet cases FFmpeg produced exactly the Part 1 RCT result,
  and OpenJPH returned the unmodified planes for HT. OpenJPEG read the mixed
  bypass baseline exactly, but failed with the earlier start.
* OpenJPEG returned the scalar control values in all four deadzone and
  trellis cases. The controls keep the signalled step and guard bits, with
  Rsiz zero for classic blocks and 0x4000 for HT. A
  [declared but unused extension](part2-signalling.md#what-callers-see)
  would change which requests Emuella admits.
* This comparison established no other independent reversible matches.
  OpenJPH terminated abnormally during the HT table calibration. That
  pairing is excluded.
  OpenJPH and OpenJPEG are not independent HT block lineages. See also
  [Emuella's provenance](../THIRD_PARTY.md). There is no independent writer
  evidence here for extensions other than sign-magnitude.

## Interpretation

The reviewed ISO/IEC 15444-2 text (revision
`cfb91bb6371f797e23b4a589faa555746fef4be6`) is catalogued as 2021 but
identifies itself as 2023 on PDF pages 1 and 3. See A.2.1 Table A.2 (page 27),
A.2.3 Table A.8 (page 29), A.2.4 Table A.12 (page 32),
A.3.3 Equation A-2 and Table A.25 (page 37), G.2.2.2 (page 98), J.2.1
(page 131), J.3.1.2.3 (pages 142–143), J.3.2.1 (page 144), E.3 Equation E-4 (page 70)
and K.2.3 (page 150). ISO/IEC 15444-1:2024 (revision
`34e5d1639b9f121807e620c001893ca9d2c8f977`) covers reconstruction choice in
E.1.1.2 (page 130), the 5-3 steps in F.3.8.1 (pages 141–142), sample overflow
in the note to G.1.2 (page 153) and the RCT in G.2.2 (page 154).
