# HTMIX decoding decision

Status: accepted. Supersedes the [HTMIX disposition](htmix-disposition.md).

## Decision

The [general Part 1 path](general-part1-decode.md) decodes HTJ2K
codestreams whose `Ccap^15` declares the HTDECLARED or MIXED code-block
population. Under MIXED, SPcod or SPcoc can signal both classic and HT
code-blocks in a tile-component (`0xC0`). The decoder discovers their
coding method from the packet contributions as described below.

The same decoder serves raw codestreams and the codestreams of admitted
JP2 and JPH files. Component requests return native samples. Rendered
requests also require [general presentation](jp2-presentation.md#general-presentation)
to admit the colour, channel mapping and sampling. The
[optional HT workspace operation](decoding-profiles.md#htj2k-decoding-and-support-admission)
can decline a codestream that ordinary decode serves.

At suite revision 25 the general path decodes every DS0 HTMIX point, of
Classes 0 and 1, within its Part 4 limits
([derived-set results](testing.md#revision-25-derived-set-results)), and
`testdata.lock.toml` claims `HTMIX` alongside `HTONLY`.

## Admission by population

`Ccap^15` bits 15 and 14 bound what each tile-component may signal (A.3.2,
PDF page 36). The general path resolves every tile-component's style before
reading any packet and admits:

| Population | Classic style (bit 6 clear) | HT style (`0x40`) | Mixed style (`0xC0`) |
|---|---|---|---|
| HTONLY | refused | every code-block HT | every code-block HT |
| HTDECLARED | every code-block classic | every code-block HT | invalid |
| MIXED | every code-block classic | every code-block HT | each code-block discovered |

A mixed tile-component's classic code-blocks may use only the style bits that
Table A.4 (PDF page 38) gives them: bits 0 and 2 (selective arithmetic coding
bypass and termination on each pass) are reserved there and are invalid. A
CAP marker that also declares Part 2 in a codestream that uses no Part 2
extension, and HT or mixed styles in a classic Part 1 codestream, stay
refused.

Both kinds of code-block share one bit-plane domain: the sub-band's Part 1
magnitude bit-plane count bounds classic and HT code-blocks alike, under the
30-plane store limit the general path already enforces.

## Discovering a code-block's method

In a mixed tile-component the first non-zero codeword segment length of an
HT code-block starts with a 0 bit and its `Lblock` exceeds 3, and a decoder
may tell the two apart by attempting HT processing (A.4 and its NOTE, PDF
page 38). The packet walker therefore keeps an undecided state per code-block
and decides it from the first contribution that carries bytes:

1. With that signature, the contribution is read on a copy of the packet
   reader as HT segment lengths (Annex B, PDF pages 40–41). If that succeeds
   with a non-empty Cleanup segment, the code-block is HT.
2. Otherwise the contribution is read as a classic length field. A non-zero
   length makes the code-block classic.
3. A zero-length contribution reads the same field in either grammar, since a
   mixed tile-component's classic code-blocks use neither bypass nor
   termination on each pass, so the code-block stays undecided.

The method is decided once and never revisited. Undecided contributions are
kept as zero-length classic placeholders. When the code-block later proves to
be HT, its first HT contribution replaces the placeholder; when only an
unretained layer decides it, the placeholder is dropped and the code-block
decodes to zero, as an HT code-block without a retained set does (B.3). A
code-block that stays undecided in every packet keeps its placeholder, which
the decoder refuses as unsupported (`Tier1Decode`): read as classic, its
passes would decode through the end-of-data fill, but read as HT it holds no
HT set, and no packet decides between them.

HT sets that lie below the sub-band's least significant bit-plane code no
magnitude bit. The decoder falls back to the last earlier set above it, and
decodes only the Cleanup pass of a set whose refinement passes lie below it;
a decoder may decode any one set (B.3) and stop after any coding pass
(ISO/IEC 15444-1 B.10.4).

## Residual risks

- A classic encoder that spends an `Lblock` increment it does not need, so
  that its first length field starts with a 0 bit and its bits also read as
  HT segment lengths, has its code-block decoded as HT. The clause offers no
  other test, and the decoder does not backtrack after an entropy failure.
  The only external evidence is the two Part 4 HTMIX codestreams of suite
  revision 25, `ds0_hm_06` and `ds0_hm_15`: every derived point decoded from
  them, in both classes, is within its limits, three of them exactly, which a
  classic code-block misread as HT would be unlikely to leave. They do not
  show whether their encoder ever spends an unneeded `Lblock` increment, so
  the risk stays open for other encoders.
- The HTONLY encoder's code-blocks under a misdeclared population or style
  decode as classic data and give other samples, or fail as damaged data.
  Nothing in the codestream distinguishes that from a genuine classic block.
- `validate_part15_packet_signalling` still skips MIXED declarations, so
  structural inspection does not prove SINGLEHT for them.
- The Part 4 HTMIX points are the only external mixed codestreams decoded
  so far. Their `B_MAGB` is at most 18, as for every revision-25 derived-set
  codestream, so mixed decoding above 18 rests on project-authored tests.

## Authority and evidence

The standards basis is ISO/IEC 15444-15:2019, clauses 7.1.1 (PDF page 12),
8.2–8.3 (PDF page 31), Annex A, A.3.2 and A.4 with Tables A.2–A.4 (PDF pages
36–38), and Annex B, B.1–B.3 (PDF pages 40–41), retrieval
`10baf9472429d52f5d6b5f9b7a892dbed395b1db`, with ISO/IEC 15444-1 B.10.4 and
E.1 for the bit-plane rules. All fixtures and explanation are project-authored;
no standards text, protected payload or external implementation is
reproduced.

Codestream tests build mixed codestreams whose classic and HT code-blocks
alternate, with HT code-blocks that open with zero-length contributions and
classic ones that open with zero-length leads. They must reconstruct the
encoder's original samples, exactly when the transform is reversible and within
the tests' tolerance for the irreversible 9-7 transform, in every progression
order and with the general constructs, and they check that placeholders are
replaced or dropped under every layer limit. Further tests cover each
population and style pairing, the refusals above, and the below-LSB fallback.
The core test `htmix_reaches_only_the_general_path` exercises component and
rendered requests for raw codestreams and their JP2 and JPH wrappers. It
also checks incremental decoding, damaged data and the optional workspace
result on raw and wrapped inputs.

## Superseded boundary

The [HTMIX disposition](htmix-disposition.md) recorded HTMIX as a deliberate
unsupported boundary and listed the state contracts a mixed decoder would
need. This decision meets them on the general path: the walker keeps an
undecided method per code-block apart from its resolved contributions, keeps
placeholder byte ownership explicit, and dispatches each resolved code-block
to its own entropy decoder before the shared quantisation and transform
stages. The retired native routes kept the earlier boundary.
