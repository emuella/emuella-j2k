# Comparing presentation and native samples

This optional [interoperability probe](interop-probes.md) needs trusted
`/usr/bin/opj_compress`, `/usr/bin/opj_decompress` and `/usr/bin/transicc`.
Use a clean checkout and an existing private directory outside it. The
report directory must be new. The offline controls need only Python 3.11+.

```sh
python3 -B scripts/test-qualify-presentation.py
export TMPDIR=/path/to/private CARGO_TARGET_DIR=/path/to/private/target
python3 -B scripts/qualify_presentation.py "$TMPDIR/presentation"
```

Read `report.json` with the [shared caveats](interop-probes.md). The commands
and digests identify the actual tools. The Little CMS banner may omit its
patch version. The following are small synthetic comparisons on a 7 × 3
unit grid from the top left, without decomposition or component transform.

- Emuella writes a raw codestream with unsigned 20, signed 18, unsigned 16
  and unsigned 12-bit components. OpenJPEG writes five signed 16-bit
  components in the reverse direction. Negative depths in the report denote
  signed samples. Each PGX must give the right sign, precision, geometry
  and exact byte extent, including four-byte storage above 16 bits.
- Emuella writes sRGB with straight opacity in JP2 and JPH. The native order
  is A, B, G, R. OpenJPEG writes a 16-bit RGBA JP2 from a generated PNG.
  Check the channel definitions and all four planes in rendered order,
  including non-zero colour at zero opacity. This checks the mapping and
  samples. PGX alone conveys no alpha interpretation. Four components
  alone do not establish opacity.
- For [restricted ICC](jp2-presentation.md#restricted-icc) the CLI writes,
  inspects, extracts the profile unchanged and decodes both the native and
  rendered samples. The cases are version 2 Input `YCbr` and version 4
  Display `3CLR` in JP2, and version 4 Input `3CLR` and Display RGB in JPH.
  A version 2 `YCbr` profile changed only to Display must be refused on
  writing and rendering while its native components remain readable.

The three matrix columns follow the codec's file-writing tests. The curves
use powers 2, 1.5 and 1. Little CMS evaluates the extracted profile directly
with relative colorimetric intent, no precalculation and built-in sRGB.
In its CGATS input the device maxima for `YCbr`, `3CLR` and RGB are 1, 100
and 255 respectively. Black, white and single-channel maxima check the
units and order. The three device samples feed the curves directly.
Align by pixel ID, clip the reported decimals to 0–255 and round to nearest
with halves upwards. Decimal reporting itself can affect the last bit.

Compare OpenJPEG's file output separately. The report gives absolute peak
and mean squared error per channel against Emuella's 8-bit rendering with
**no pass threshold**. A peer returning device samples unchanged supplies
no evidence of ICC conversion. A constant `YCbr` case isolates variation
across pixels. This is a control, not another profile. OpenJPEG may itself
link Little CMS, so the two paths do not establish separate colour engines.
