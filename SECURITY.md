# Security policy

Please report suspected vulnerabilities privately to the project maintainer
before opening a public issue. Include the affected version, a minimal input or
reproducer when safe to share, and the expected security impact.

JPEG 2000 inputs are untrusted data. Parser and decoder changes must retain
checked length arithmetic, bounded allocation, explicit unsupported cases, and
fuzz coverage. Tests must not invoke downloaded binaries or materialize an
external corpus without an explicit operator action.

Decode allocation is bounded by built-in caps on samples and on the state that
packet parsing holds. On the general Part 1 path, whatever the number of
threads, the 32-bit coefficient planes held at once take at most 1 GiB and the
packet state at most 2 GiB; see the
[resource bounds](docs/general-part1-decode.md). Those caps still let a tiny
input that declares a large image use gigabytes of memory.
Applications that decode untrusted input through the Rust API should lower the
output bound with `DecodeLimits::max_output_samples`, which is checked from
headers before decode work; see
[caller decode limits](docs/rust-api.md#caller-decode-limits). The limit counts
output samples; internal working storage on some routes can exceed it, and
packet state covers whole tiles, whatever part of them a request decodes. The C
API, Python and CLI adapters cannot set this limit yet and keep the built-in
caps.
