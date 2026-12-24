# JPIP

JPIP (ISO/IEC 15444-9) lets a client view a region of a large image after it has
received only the data that the region needs, and improve the picture as more
arrives. This document states the model for the whole of JPIP in Emuella, and
says which parts of it exist.

Clauses and annexes are of ISO/IEC 15444-9:2023, which is also ITU-T T.808
edition 2 (12/2022), retrieval revision
`22382b710222cc98b16da9afde6421abf07c39ef`. Pages are PDF pages. A third edition
(June 2026) exists. This project does not hold it and claims nothing of it.

What is described here is implemented from the text and self-checked. No other
JPIP program has been tried against it, and conformance to a profile of Annex J
(pages 107 to 110) is not claimed.

## Parts

| Part | Where | State |
|---|---|---|
| Messages, requests, response headers, sessions and cache models | `emuella-jpip` | [Exists](#the-protocol-package) |
| Data-bins: which bytes of a codestream or file are in which bin, and the ordered bins of a view window | `emuella-j2k-core`, through the facade | Planned |
| Reconstruction: a codestream or file from what a client has received | `emuella-j2k-core`, through the facade | Planned |
| Server and client over HTTP | `emuella-jpip-http`, a new package on the standard library alone | Planned |
| `serve` and `fetch` | `emuella-j2k-cli` | Planned |

Each part knows only what it must:

- `emuella-jpip` has no dependencies, no I/O, no clock and no knowledge of a
  codestream. It builds without the standard library and for WebAssembly. Where
  a rule depends on the image, it asks the caller through a trait, `Layout` or
  `Bins`.
- The codec finds bins and puts them together again. It knows nothing of
  requests or sessions.
- `emuella-jpip-http` owns sockets, time limits, threads and the choice of
  channel names, and joins the other two.

## The model

A client asks for a *view window*: a size for the whole image, a region of it,
and perhaps some components, a number of quality layers or a number of bytes.
The server answers with *messages*. Each holds a run of bytes of one *data-bin*
and says which. There are two forms of response:

- a JPP-stream has a bin for each precinct, for the header of each tile, for the
  main header and for the metadata;
- a JPT-stream has a bin for each tile, with its tile-parts whole, and the same
  bins for the main header and the metadata.

A client keeps what it receives, and may ask for the same window again to get
the rest. A server avoids sending what the client holds. It knows that in one of
two ways. A request on its own states the client's cache. A request in a
*session* need not, since the server remembers what it sent. A session has one or
more *channels*, each with its own order of requests, and one model of the
client's cache for each target (Annex B, pages 35 and 36).

One target is one raw codestream, or one JP2 or JPH file. It has a single
codestream, whose index is 0.

### Partial data and damaged input

The decoder refuses damaged or truncated codestreams, and JPIP does not change
that. A partial cache is not a damaged codestream: each bin says how many of its
bytes have arrived, and its last byte is marked. Reconstruction will use only
packets that are complete, and will write each absent one as an empty packet,
which Part 1 allows. The decoder then reads a codestream without faults that
holds fewer layers or resolutions. Bytes that break the rules of a message, that
contradict bytes received before, or that do not form the packets they are said
to form, are an error and not a gap.

## Request fields

"Used" fields are read into `Query`. "Ignored" fields are passed over, which the
text requires or allows, and `Query::ignored` lists them. "Refused" fields give
status 501. A name that the text does not define gives status 400, and so does a
field that is there twice (C.1.2, page 38).

| Field | Clause, page | Treatment |
|---|---|---|
| `target` | C.2.2, 39 | Used. A name that the server looks up in its catalogue, and never a path. |
| `subtarget` | C.2.3, 39 | Refused. A target is served whole. |
| `tid` | C.2.4, 40 | Used. |
| `cid`, `cnew`, `cclose`, `qid` | C.3, 40 and 41 | Used. |
| `fsiz`, `roff`, `rsiz` | C.4.2 to C.4.4, 45 and 46 | Used, with every rounding of `fsiz`. |
| `fvsiz`, `rvoff`, `rvsiz` | C.4.5 to C.4.7, 46 and 47 | Refused. They are for data of more than two dimensions. |
| `comps` | C.4.8, 47 | Used, with ranges. |
| `stream` | C.4.9, 47 | Used, with ranges and sampling. Refused when codestream 0 is not among those named. |
| `context` | C.4.10, 48 to 53 | Refused. It names layers and tracks of JPX and MJ2 files, which have several codestreams. |
| `srate`, `drate` | C.4.11, 53, and C.7.4, 62 | Ignored. They rate codestreams against each other, and there is one. |
| `roi` | C.4.12, 53 and 54 | Ignored. The server names no regions, answers `roi=no-roi`, and serves `roff` and `rsiz`. |
| `layers` | C.4.13, 54 | Used. |
| `mctres` | C.4.14, 54 | Refused. It is for the component transforms of Part 2. |
| `metareq` | C.5.2, 56 to 60 | Used, with roots, depths, limits, qualifiers and priority. |
| `len`, `quality` | C.6, 60 | Used. |
| `align`, `wait`, `type` | C.7.1 to C.7.3, 60 to 62 | Used. |
| `sendto`, `abandon`, `barrier` | C.7.5 to C.7.7, 62 to 64 | Ignored. They have a meaning only for channels over UDP. |
| `twait` | C.7.8, 64 | Used. |
| `model`, `tpmodel`, `need`, `tpneed`, `mset` | C.8, 64 to 69 | Used, in every form. |
| `upload` | C.9, 69 | Refused. The server changes no image. |
| `cap`, `pref` | C.10.1 and C.10.2, 69 to 75 | Used. |
| `csf` | C.10.3, 75 | Ignored. It is advice on the order of data. |
| `handled` | C.10.4, 76 | Used. |

`Field::ALL`, `Field::treatment` and a test hold this table to the code.

Also outside JPIP in Emuella are:

- the transports over TCP and UDP (Annexes G, H and K). `cnew` may ask for them,
  and the server grants a channel over HTTP if the request allows that too, or
  else serves the request as if it had asked for no channel;
- more than one codestream in a target;
- encryption and authentication. The server will listen on the local machine
  unless told otherwise, and one that others can reach needs a reverse proxy in
  front of it that provides both.

## The protocol package

### Requests and replies

`Query::parse` reads a request within `QueryLimits`, and `Query::encode` writes
one. A `Query` that `parse` would refuse cannot be written. A `FieldError` names
the field, says whether it is malformed, not supported or over a limit, and has
the status that answers it.

`Window::for_query` finds the resolution and the region that serve a request, by
the equations of C.4.1 (pages 42 and 43). It works in integers of 128 bits, so no
size that a request can hold overflows. `Reply::to` makes the headers that follow
from the request, and `Reply::set_window` those that say how the window served
differs from the one asked for. `Reply::parse` is the client's side of both.

### Sessions

`Sessions` decides which request has its turn. It holds no socket and no clock:
the caller gives it the time in any unit. For each request, a server calls
`arrive`, then `turn` until that says to start. It makes the response with the
`model` of the session, asks `interruption` between messages, and calls `finish`
whatever has happened.

- Requests with a `qid` have their turn in its order, and wait for the ones that
  are missing. Those without one go in the order in which they came.
- A request takes over from the one before it, unless it has `wait=yes`. A
  response under way ends at its next message, and a request that had not
  started is answered with status 202.
- A new channel starts with the capabilities and preferences of the channel that
  asked for it. After that each has its own.
- A request that is refused changes nothing, but its `qid` counts as used
  (D.1.4, page 78). `Query::sender` finds the channel and the `qid` of a query
  that could not be read, and `Sessions::refuse` records them. A channel with
  more such numbers in store than it can remember is closed, so that no request
  waits for one that will not come.
- A request for a new channel that there is no room for is served without one,
  on the channel that it names or on its own (C.3.3, pages 40 and 41). Only one
  that names another target than its channel's is refused.

### Cache models

`ServerModel` holds which bytes of which bins the client has. It takes every form
of statement: single bins by class and number, with a count of bytes or of
layers; all bins of a class; precincts by tile, component, resolution and
position, with ranges and wildcards; tile-parts; and removals of each.

A server must obey a removal and may pass over an addition (C.8.1, page 64). So
when a statement would cost too much room or work, an addition is dropped and a
removal clears more than it had to. Either way the client is sent bytes that it
holds, and never goes without bytes that it lacks.

For a request on its own, statements on many bins at once are kept as they are
and looked at when a bin comes up, so their cost does not depend on the size of
the image. There may be 64 of them.

On the client, `Statement::declare` says what a `Cache` holds, and
`Statement::correct` what has gone from it or been added since the server last
knew.

### Responses

`Responder` takes an ordered plan of `Step`s, each a bin with a number of bytes or
layers, or the whole of it. It leaves out what the client holds and gives one
message at a time, as a header and a range of the bin for the caller to read. It
keeps to `len`, to the server's own limits and, on request, to the natural
boundaries that `align` asks for (C.7.1, pages 60 and 61). It can write the
longer headers with an auxiliary value (A.2.2, pages 25 and 26).

It ends with one of the reasons of D.3 (page 84):

| Reason | Code | When |
|---|---|---|
| Image done | 1 | The caller says that the plan was for all of the target. |
| Window done | 2 | The plan is worked through. |
| Window change | 3 | A later request took over. |
| Byte limit | 4 | No further message fits in `len`. |
| Quality limit | 5 | The caller says that the plan ended at the quality asked for. |
| Session limit | 6 | The session's time is up. |
| Response limit | 7 | A limit of the server's own was reached. |
| Unspecified | 255 | Any other, such as a plan with a bin that does not exist. |

`Decoder::for_stream` reads the messages of one form in pieces of any size, and
refuses bins of the other form. It passes over classes that the text reserves and
codestreams other than 0. `Cache::for_stream` keeps the bytes, and refuses any
that contradict what it holds.

### The older interface

`Request`, `ResponseFields`, `deliver` and `Cache::new` are an earlier interface
for one narrow form of request. They behave as before. The
[package's README](../crates/emuella-jpip/README.md) describes them.

## Limits

A server takes every client to be hostile, and a client every server. Each
quantity that the other side chooses has a limit that applies before it is used.

| Quantity | Limit | Set by |
|---|---|---|
| Length of a query, and entries of any list in it | `QueryLimits`: 64 KiB and 4,096 | Caller |
| Entries of a list in a reply | The argument of `Reply::parse` | Caller |
| Sessions, channels of one, requests waiting on a channel, bins in a model, capabilities of a channel, idle time and lifetime | `SessionLimits` | Caller |
| Separate runs of `qid`s that a channel remembers as refused | The requests that may wait on it, after which the channel is closed | Caller |
| Colour methods that a channel remembers from `pref` | `QueryLimits::entries` | Caller |
| Bins in the model of a request on its own | The argument of `ServerModel::for_request`, or the request's statements on single bins if they are more | Caller |
| Statements on many bins in a request on its own | 64 | Fixed |
| Entries of a model that the statements of one request may visit | 2^20, after which a removal clears the model | Fixed |
| Separate runs of bytes held in the model of one bin | 16, after which one is forgotten | Fixed |
| Body of a message, number of messages, bytes and steps of a response | `ResponseLimits` | Caller |
| Body of a message that is received | The argument of `Decoder::for_stream` | Caller |
| Bytes, bins, runs in a bin and length of a bin in a client's cache | `CacheLimits` | Caller |

Numbers are unsigned and of at most 64 bits. A larger one is refused, and is
never cut short.

The server and client over HTTP will add limits on connections, on the time that
a peer may take to send or to receive, and on the length of headers.

Names of channels are the only thing that keeps one client out of another's
session, so a server must choose them so that they cannot be guessed. The package
checks their syntax and that they are not in use, and makes none.

## Readings chosen

Where the text leaves something open, or could be read in two ways:

- **First `qid`.** When the request that opens a channel has no `qid`, the first
  one on the channel that has may be 1 or 2, since the opening request may or may
  not count as the first (C.3.5, page 41). When both wait, 1 goes first.
- **`qid=0`** is the same as none.
- **`twait`** gives the latest time at which the request should take over
  (C.7.8, page 64). It takes over at once, which is never too late.
- **Crossed corners.** A range of tiles or of positions gives two corners of a
  rectangle (C.8.1.3, pages 66 and 67). When the first is to the right of the
  second, an addition adds nothing, and a removal takes away every number from
  the first to the second.
- **Forms for one kind of request.** The text allows wildcards and ranges of bins
  only without a session. When the request that asks for a new channel has them,
  it is answered on its own and gets no channel.
- **A `tid` that differs.** What a request says of its cache is passed over when
  its `tid` is not the target's present one, since it is about other data. A
  client that asks with `tid=0` is told the present one.
- **A claim to more than there is.** When a client says that it holds more bytes
  than a bin has, without saying that it holds the whole bin, it is sent an empty
  last message.
- **Preferences not known** are kept to be given back when they have `/r`, and
  passed over otherwise (C.10.2.1, page 71).
- **`+` in a query** is refused. Annex F (pages 88 and 89) gives the syntax of a
  URL, in which it stands for itself, but forms use it for a space.
- **A limit exceeded** in a request is answered with status 501, as a thing that
  this server does not do.
- **Another host in `JPIP-cnew`.** `NewChannel` gives a client what the server
  said. Whether to follow it to another host is for the client to decide.

## Checks

The tests of `emuella-jpip` were written from the text, with cases of the
project's own:

- requests, headers and messages worked by hand, byte by byte;
- each refusal, each rule on fields that go together, and every truncation of a
  stream in both forms;
- the choice of resolution for each rounding, and regions for many small sizes
  against the rule applied one sample at a time;
- random statements in every form against a model that keeps a flag for each byte
  of a small target;
- responses for every small `len`, with and without alignment, until the client
  has each byte;
- clients that drop bins and lose the ends of responses, and must still get
  every byte of what they ask for;
- random calls to the sessions, whose limits must hold.
