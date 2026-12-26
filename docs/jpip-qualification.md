# JPIP over HTTP with CADI 3.1

The independently developed [CADI](https://gici.uab.cat/CADI/index.html)
client read a complete greyscale image from Emuella. It also read a reduced
image and a first quality layer. **Neither direction passed all the cases.**
The Emuella client received image data from the CADI server but could not
reconstruct the image. These observations apply to the commands and builds
below. They establish no general JPIP conformance or security property.

## What was compared

The target is a 39 × 35, unsigned, 8-bit greyscale image with sample
`(37*x + 71*y + 13*x*y) mod 256` from the top left. The
[command](command-line.md#encode) encodes a single tile in a raw Part 1
codestream called `grey.jpc`, with one reversible decomposition and three
layers in LRCP order. The options are `--levels 1 --passes 1,7,all --style
terminate`. A control omits `--style terminate`. The observer checks the SIZ
and COD fields. A second encode with `--plt` identifies the six packet
lengths only after the packet bytes match those of the target.

A byte relay between the two programs forwards each connection unchanged.
The [observer](../scripts/qualify_jpip.py) separately reads the HTTP requests,
responses, chunks and JPIP messages. It compares target and channel
identifiers in memory, checks the requested window and response fields,
tracks offsets and final bytes of the bins and checks the termination reason.
Only one component and one precinct per resolution are present. An offset
window can therefore require every packet. These tests do not measure savings
from precinct selection or prove component isolation.

The byte limit counts JPIP headers and bodies before EOR. Response wire
counts also include EOR, HTTP headers and chunk framing. The
[explicit-window client](../crates/emuella-jpip-http/examples/qualify.rs) reports
cumulative requests, wire bytes, cache bytes and the last EOR code after
each fetch. The observer compares all four and accounts for the subsequent
channel close separately. The client waits only for the close response head.

## CADI client with Emuella server

Each invocation requests JPP without a channel, first for discovery, then
with the returned target identifier, an explicit frame and region, component
0 and the layer count. The observer checks the main header, empty metadata
and tile-header bins as applicable, and each precinct against the original
packets through the requested layer. Discovery and completed windows end
with EOR 2. The client writes one raw unsigned byte per sample. A different
byte count disqualifies the picture before any comparison.

| Requested view | Observed picture |
| --- | --- |
| Whole, three layers | All 1,365 samples equal the input |
| Half resolution, 20 × 18 | All 360 samples equal a local decode of the target with `--reduce 1` |
| Full resolution, first layer | All 1,365 samples equal a local decode of the target with `--layers 1` |
| 19 × 13 at (0, 0) | 32 of 247 differ from the source crop, peak error 64 |
| 19 × 13 at (5, 9) | 528 bytes instead of 247 |
| Whole with `len=512` | Precinct prefixes, EOR 4 and a partial display. No sample pass assigned |
| Whole, default code-block style | 1,359 of 1,365 differ, peak error 241 |

The two partial references test transport and reconstruction at that
selection. They use Emuella's local decoder. The two requested crops and the
default-style case had the expected packet bytes on the wire. OpenJPEG
2.5.4 decoded the very same default-style target exactly outside JPIP. The
style switch changes the termination of coding passes (ISO/IEC 15444-1:2024
A.6.1, Table A.19, PDF page 49). These comparisons localise the observed
differences to the external reading path without identifying its cause.

## Emuella client with CADI server

| Request | Observation |
| --- | --- |
| `fetch` with an explicit non-default port | HTTP 400 on discovery |
| `fetch` on the default HTTP port | Discovery succeeded. The next request with both target and channel identifiers received HTTP 400. The close received HTTP 200 |
| Explicit 39 × 35 JPP, three layers, `len=4096` | HTTP 200, EOR 2, channel granted and close acknowledged. Both precincts and the main header matched. Reconstruction rejected the tile-header bin |
| Same explicit view, JPT | HTTP 200 with JPP content type. The client refused it |

The JPP tile-header bin contained the ten bytes from `Lsot` through
`TNsot` alone. No marker introduced them. This tile has no tile header
marker segments apart from SOT, so the bin could be empty or contain SOD.
Removing the extra bytes in transit would hide the discrepancy. In the JPT
case the requested return type was unavailable in this exchange. A server
unwilling to provide any requested type must return an error. The HTTP 400
responses above describe this pairing only. A channel identifier permits
omitting the target identifier.

The protocol references are ISO/IEC 15444-9:2023, retrieval revision
`22382b710222cc98b16da9afde6421abf07c39ef`, A.2.1–A.2.3 and A.3.2–A.3.6
(PDF pages 24–28), C.2.1 (39), C.4.2 (45), C.4.13 and C.5.1 (54), C.6.1
(60), C.7.3 (61) and D.3 (84). The Part 1 retrieval revision is
`34e5d1639b9f121807e620c001893ca9d2c8f977`.

## Reproduction

Use a clean checkout and the prerequisites for the
[optional probes](interop-probes.md). Run the observer tests alone with
`python3 -B scripts/test-qualify-jpip.py`. They use authored inputs and no
external programs or sockets.

For the live comparison use Linux with Bubblewrap, unprivileged user and
network namespaces, OpenJDK 27 with configuration at `/etc/java-openjdk`,
OpenJPEG 2.5.4 and the two unmodified CADI 3.1 archives
`CADIClient.jar` and `CADIServer.jar` in a directory you supply. Use only
trusted local installations authorised for these tests. The script checks
the SHA-256 pins of the archives, Java launcher, VM and modules. It acquires
no peer. The Rust toolchain and locked dependencies need to be available
locally. Choose a private existing working directory outside the checkout
and a fresh output name.

```sh
TMPDIR="$WORK" CARGO_TARGET_DIR="$WORK/build" \
    python3 -B scripts/qualify_jpip.py "$WORK/cadi" "$PEERS"
```

The controller and both peers run in a new network namespace with only
loopback, a private temporary filesystem and read-only program inputs.
The relay uses port 80 inside that namespace so the HTTP authority can
omit a port. Only the namespace has the capability to bind that port.
The server listens on port 31000 inside the same namespace. Never expose
the test servers to other hosts.

The private `report.json` binds the source and executable identities,
commands and synthetic inputs to the observations. A complete report
includes refusals and discrepancies. It also includes two **self-checks**
of Emuella with itself. Both JPP and JPT needed continuations at 512 bytes,
returned no new messages on a repeated window, acknowledged close and
reconstructed the original samples. No independent JPT exchange succeeded.
The observer supports only the HTTP framing and serial requests in these
cases. Keep the private report local and apply the
[provenance rules](../CONTRIBUTING.md#standards-and-implementation-provenance)
to any published summary.
