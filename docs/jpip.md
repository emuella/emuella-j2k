# JPIP

JPIP (ISO/IEC 15444-9) lets a client view a region of a large image after it has
received only the data that the region needs, and improve the picture as more
arrives. This document states the model for the whole of JPIP in Emuella, and
says which parts of it exist.

Clauses and annexes are of ISO/IEC 15444-9:2023, which is also ITU-T T.808
edition 2 (12/2022), retrieval revision
`22382b710222cc98b16da9afde6421abf07c39ef`. Pages are PDF pages. A third edition
(June 2026) exists. This project does not hold it and claims nothing of it.

Emuella implements the protocol from the text. The
[independent comparisons](jpip-qualification.md) cover a small subset of the
client and server over HTTP. Conformance to a profile of Annex J (pages 107 to
110) is not claimed.

## Parts

| Part | Where | State |
|---|---|---|
| Messages, requests, response headers, sessions and cache models | `emuella-jpip` | [Exists](#the-protocol-package) |
| Data-bins: which bytes of a codestream or file are in which bin, and the ordered bins of a view window | `emuella-j2k-core`, through the facade | [Exists](#the-data-bins) |
| Reconstruction: a codestream or file from what a client has received | `emuella-j2k-core`, through the facade | [Exists](#reconstruction) |
| Server over HTTP | `emuella-jpip-http`, on the standard library alone | [Exists](#the-server) |
| Client over HTTP | `emuella-jpip-http`, on the standard library alone | [Exists](#the-client) |
| [`serve`](command-line.md#serve) and [`fetch`](command-line.md#fetch), for the command line | `emuella-j2k-cli` | Exists |
| [`JpipServer` and `JpipClient`](python-binding.md#jpip), for Python | `emuella-j2k-python` | Exists |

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
bytes have arrived, and its last byte is marked. [Reconstruction](#reconstruction)
uses only packets that are complete, and writes each absent one as an empty
packet, which Part 1 allows. The decoder then reads a codestream without faults
that holds less of the picture. Bytes that break the rules of a message, that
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
- encryption and authentication. The server listens on the local machine unless
  told otherwise, and one that others can reach needs a reverse proxy in front of
  it that provides both.

## The protocol package

### Requests and replies

The [protocol example](../crates/emuella-jpip/src/lib.rs) projects a
requested region onto an image whose origin is away from zero.

`Query::parse` reads a request within `QueryLimits`, and `Query::encode` writes one.
Limits apart, a `Query` that `parse` would refuse cannot be written, and the fields
that `parse` passed over are not written again. A `FieldError` names the field, says
whether it is malformed, not supported or over a limit, and has the status that
answers it.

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
- A channel whose opening request is given up before its turn is closed at once,
  since no client knows its name.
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

A caller that cannot hold the whole plan may hand it over in parts. The response
ends after each, and `Responder::resume` gives the plan back to be filled again,
with the same limits for all parts together.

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

## The data-bins

`DataBinIndex` opens a raw codestream, or a JP2 or JPH file with one codestream,
from memory or from any `CodestreamSource`. It takes whatever the general decoder
reads: every progression order and change of it, tile-parts in any order, packet
headers in the packets or packed in PPM or PPT marker segments, HTJ2K, and in a
raw codestream the Part 2 extensions that the decoder has.

It keeps the headers of the codestream and the places of the file's boxes, and
no packet body. `DataBinTiles::bins` finds the packets of one tile by the walk
that a decode makes, with the same checks. It reads the tile 4 KiB at a time and
keeps 16 bytes for each packet, in a `TileBins` that the caller may hold for as
long as it likes. Damage in a tile is found then, and not when the index opens.

### What each data-bin has

| Data-bin | Clause and page | Contents |
|---|---|---|
| Main header | A.3.5, 28 | Everything before the first SOT marker |
| Tile header | A.3.3, 27 and 28 | The marker segments of the tile's tile-part headers, in order, without SOT and SOD. It exists when it is empty |
| Tile | A.3.4, 28 | The tile's tile-parts, whole and in order |
| Precinct | A.3.2, 26 to 28 | The precinct's packets in the order of their layers, with their headers, SOP and EPH where those are in the tile-parts |
| Metadata | A.3.6, 28 to 34 | Boxes, as below |

`DataBinIndex::read` and `read_precinct` read any part of one.
`TileBins::layer_end` gives the end of each layer in a precinct, and
`DataBinIndex::boundary` the ends that a message in another data-bin may stop at
without cutting a tile-part or a box (C.7.1, pages 60 and 61).
`TileBins::layers_complete` and `levels_missing` give the auxiliary values of
A.2.2 (pages 25 and 26).

### What a view window needs

`DataBinTiles::plan` turns a `DataBinWindow` into a `WindowPlan` by the headers
alone, without reading a tile. For a JPP-stream, `WindowPlan::precinct_steps`
gives the main header, the header of each tile that the window touches, and then
the precincts: all of the first layer from the lowest resolution up, then the
second layer, and so on. A response that is cut short then holds the whole window
at a lower quality. For a JPT-stream, the plan names the tiles, and
`TileBins::window_end` says how much of each must be sent.

The plan has each precinct that a sample of the window depends on:

- An edge that falls between two samples of a component moves outwards.
- Where the image starts before the first sample of a component, that sample
  shows there too, as it does in a rendered picture.
- One level of synthesis reaches two places further with the 5-3 transform, and
  four with the 9-7 transform, on each side. The plan follows that down to the
  lowest resolution.
- A window that wants one of the first three components of a tile with a
  component transform gets all three. With a component transform of Part 2, it
  gets every component.
- Where Part 2 gives a tile-component other sub-bands or another kernel, the plan
  takes every precinct of the resolutions that the window needs.

### Metadata

Metadata-bin 0 has the boxes at the top level of the file, in order. The box of
the codestream is replaced by a placeholder that names codestream 0. Each other
box longer than 256 bytes, except the signature and File Type boxes, is replaced
by a placeholder too, and its contents are a metadata-bin of their own, numbered
from 1 in the order of the file. No box inside another is replaced. A raw
codestream has metadata-bin 0 alone, which is empty.

`DataBinIndex::window_boxes` gives what every view window needs of them (C.5.1,
pages 54 and 55): metadata-bin 0 and the contents of the JP2 Header, Reader
Requirements and Composition boxes. `box_steps` answers a request for boxes by
type, depth and amount (C.5.2, pages 56 to 60), with the placeholders that lead to
them.

## Reconstruction

`rebuild_codestream` makes a raw codestream of the data-bins that a client holds,
and `rebuild_file` a JP2, JPH or JPX file, or the raw codestream if that is what the
target was. The caller lends the start of each data-bin, up to the first byte
that has not come, and says whether that is all of it. `Cache::held` gives
exactly that. The result is a `RebuiltImage`, or the data-bin that must come
first:

- A codestream needs the whole main header. A file also needs all of metadata-bin
  0 and of the boxes that say how to show the image.
- Everything else may be absent. `RebuiltImage` counts the packets that are in
  the result, those that are not, the tiles without a header and the boxes left
  out. `is_complete` says that nothing is missing.

The codestream crate does the work, by the walk that finds the packets for a
server, with the checks of a decode.

### Why a partial cache is not a guess

The decoder still refuses damaged input, and there is no way to ask it for less.
What it reads here is a codestream without faults:

- **A packet is copied only when all of it is held**, header and body. Its bytes do
  not change, but for an SOP marker segment, which is dropped.
- **An absent packet is written as an empty one**: a zero bit, padded to a byte, and
  an EPH marker where COD asks for one. It says that no code-block has more data
  in that layer (ISO/IEC 15444-1 B.9 and B.10.3). It is what an encoder writes
  that has nothing to add.
- **After the first absent packet of a precinct, its later ones are absent too.**
  The header of a packet can be read only after those before it.
- **A tile without its header gets empty packets alone**, as the main header
  describes it. Its samples are those of coefficients that are all zero. The header
  could change how data is coded, and there is no data.

So the picture is exactly the one that the decoder gives for the packets that are
held. More data may improve it, and never contradicts it.

**Damage is refused.** This is anything that no codestream could have: a packet
that breaks the rules, a data-bin that is marked whole and ends inside a packet
or has more than its packets, or a tile-part that is out of place. A data-bin
that is not whole may end anywhere, but the bytes that it has must be the start of
sound ones. A tile's header may replace COD and QCD of the main header, though not
SIZ. So when those two do not agree with the rest, and the header of a tile has
not come, the answer is that it must come, and no picture is given.

### What the codestream has

It has the main header and the marker segments of each tile, and so the coding of
the original. These differ:

- Each tile has one tile-part, in the order of the tiles.
- Packet headers are in the packets. TLM, PLM, PLT, PPM and PPT are left out, and
  so are the precinct lengths of Part 2, RLT (ISO/IEC 15444-2:2023 A.3.14, PDF
  pages 51 and 52), since what they say would be false. They are the only marker
  segments of Part 2 with the lengths of packets.
- Rsiz no longer declares Part 2 where RLT was all that the headers use of it, or
  where only the headers that are absent may use it (Table A.2, page 27). CAP then
  loses its entry for Part 2, and is left out when it has no other (ISO/IEC
  15444-1:2024 A.5.2, PDF pages 44 and 45). No other field tells of RLT.
- A tile's POC marker segments are joined in its one header.

The encoded blocks are the same bytes, so a full cache gives the original
samples. Marker segments that name a profile stay as they were, though the new
tile-parts and markers may not keep to that profile's rules.

It takes memory for the result, for the headers once more, and for the packet
state of one tile at a time.

### What the file has

The boxes are those of the metadata-bins, with each placeholder replaced by the
box that it stands for, or by the equivalent that it offers when that is what is
held (A.3.6.3, pages 31 to 33).

- The signature, File Type, JP2 Header, Reader Requirements, Codestream Header,
  Compositing Layer Header, Composition and Compositing Layer Extensions boxes are
  waited for, with everything in them.
- One thing in them may be absent: a Colour Specification box after the first. A
  reader of JP2 files ignores it (ISO/IEC 15444-1:2024 I.5.3.3), and a server may
  leave it out. The same is done in the Colour Group box of a JPX file, though a
  JPX reader may choose among its colour specifications, so `absent_boxes` counts
  each one that is left out.
- A Fragment Table box is waited for too, and a file with one is then not supported.
- Any other box at the top level that is not held whole is left out and counted.
- So is one that has a cross-reference or an index in it, or is one, and so is the
  Movie box of a Motion JPEG 2000 file, since what these say of places in the
  original file (ISO/IEC 15444-2 and 15444-3, and Annex I of this part) would be
  false. `is_complete` is then never true. When one is in a box that is waited
  for, the file is not supported.
- A file with no codestream, or with two, is not supported.

## The server

`Server::start` takes a `Catalogue` and `ServerOptions`, and answers until the
`Server` is stopped or dropped. One thread accepts connections, and each
connection has a thread of its own.

### Targets

The caller adds each image with a name, an identifier and a `CodestreamSource`. The
server never opens a file, and a name from a request is only looked up. A name may
have `/` in it, but does not start with one, is not empty and has no control
characters. An identifier has 1 to 255 ASCII letters, digits, `-`, `.` and `_`, and
is not `0`. No two images share either.

A request names its target by `target`, or else by the channel in `cid`, by the
path of the URL, or by `tid`, in that order (C.2.1, pages 38 and 39). The identifier
is the server's `tid`. Clients keep what they have received under it, so it must
change when the image does. The source must give the same bytes for as long as the
server runs. The server does not check that they are the same, and only a source
can tell. How the `serve` command does so, and what it cannot see, is told
[there](command-line.md#serve).

### Whom it answers

The server listens on `127.0.0.1`, on a port that the system chooses, unless
`ServerOptions::address` says otherwise. It answers requests for `localhost`, for
a numeric address and for the names in `ServerOptions::hosts`, and gives any other
`Host` status 421. A page in a browser could otherwise reach a server on the same
machine through a name of its own.

There is no encryption, no authentication and no limit on what one client takes of
the room for all. A server that others can reach needs a reverse proxy in front of
it for these. Everyone who can reach the port can see every image in the catalogue.

### HTTP

It takes GET with the fields in the URL and POST with them in the body (F.2,
pages 88 and 89), one request after another on a connection. HEAD and OPTIONS,
which F.5 leaves to the server, get status 405. A response is sent in chunks, or
to the end of the connection for a client of HTTP/1.0. It is marked `no-cache`. A
request whose length could be read in two ways is refused.

`type` chooses the form of the response. Without it, an `Accept` header that lists
`image/jpt-stream` and not `image/jpp-stream` gets that form, and all others get
JPP. On a channel, a request without `type` gets the form that the channel has. The
parameter `ptype=ext` or `ttype=ext` of a type gets the longer message headers
(C.7.3, pages 61 and 62).

| Status | When, besides a query that cannot be read |
|---|---|
| 202 | A later request on the channel took over before this one had its turn |
| 400 | A `qid` that has been used, a channel of another target, `cclose` for channels of several sessions, or fields both in the URL and in the body |
| 404 | The catalogue has no such target |
| 415 | None of the types asked for can be given, or the channel has the other form |
| 500 | The image cannot be read, or the memory for packets and plans is too small for the request. This is so before the request has its turn on a channel |
| 501 | A field that is refused, a request over a limit on fields, statements, capabilities or kinds of box, or a preference with `/r` that cannot be met, which `JPIP-pref` names |
| 503 | The channel does not exist or has ended, there are too many connections or requests waiting, the request waited too long for its turn, the server stops, or time ran out before there was any data |

HTTP's own faults have the statuses that HTTP gives them: 400, 405, 408, 411, 413,
414, 415, 417, 421, 431, 501 and 505.

A request that gets status 400 or above changes nothing that the server keeps, but
for its `qid` (D.1.4, page 78). What it says of the client's cache is not taken in,
and no channel is closed or opened. So the plan of a window is made before the
request has its turn on a channel, or closes any. After that it is not refused,
unless nothing has been sent, no channel is closed, and it is on its own or opens
the first channel of a session. When the image cannot be read then, or time runs
out, it gets status 200 and a response that may have no data, with reason 255 for an
image that cannot be read or 7 for a limit.

### A response

Boxes asked for with priority come first, then those that every window needs, the
main header and the image in the order of the window's plan, and at the end the
other boxes asked for. A request for metadata alone gets only the boxes it asks for.
The packets of a tile are looked up when the response comes to the tile. Not more
than 32 KiB and one message are put together before they go out.

What a session holds as sent follows what went out. When a source fails, the
messages that could not be made are taken back. When a connection breaks in the
middle of a response, all of that response is, since the server cannot know how
much of it arrived. A client that has some of it can say so with `model`, and one
that has lost an earlier response must.

### Limits of the server

`ServerLimits` has these, with these defaults:

| Quantity | Default |
|---|---|
| Connections, and requests on one | 64 and 1,000 |
| Bytes of a request's line and headers, number of headers, bytes of a body | 32 KiB, 100 and 64 KiB |
| Time between requests, for a request to arrive, and for its turn on its channel | 60 s, 10 s and 30 s |
| Time for the client to take one part of a response, and for all of it | 20 s and 60 s |
| Time for responses to end when the server stops | 2 s |
| Sessions, channels of one, requests waiting on a channel | 32, 4 and 8 |
| Length of a query, and entries of any list in it | 64 KiB and 4,096 |
| Bins in the model of a session, or of a request on its own | 16,384 |
| Capabilities remembered for a channel | 64 |
| Idle time and lifetime of a session | 5 minutes and 12 hours |
| Body of one message, and bytes of a response | 64 KiB and 256 MiB |
| Steps of a response: data-bins, and layers of them, that it looks at | 262,144 |
| Memory for the packets of tiles and the plans of windows | 256 MiB, with a half for each |
| Tiles whose packets are found at the same time | 1 |

A connection over the limit gets status 503 and is not read. It may break before
the client has read that, since the server does not wait for its request, and some
systems then drop the answer. To make this rare, the last eight of them stay open
until others take their place or the server stops. A client must be ready for a lost
connection all the same.

One request may ask for 64 kinds of box, which is fixed. The time for a response
counts from when its request has arrived, so it includes the wait for its turn.

A response that reaches a limit of time, bytes or steps ends with reason 7, and the
same request on the channel goes on from there. Steps over what the client holds
count too, so a window with more steps than the limit never ends with reason 2. It
must be asked for in smaller parts. So must one with more data-bins than the model
of a session has room for, as those over it are forgotten and sent again.

Packets of tiles are kept for as long as there is room, and those used longest ago
go first. The tile with the most packets must fit in its half, with 16 bytes for
each packet. Finding them takes more memory for a while, which is why few tiles
may be at it together. A request that says what it holds of a tile, in layers or by
place, has the packets of that tile looked up as well, and no request holds on to
packets while it waits for others or for its client. There is no limit for each
client and no order among requests that wait for packets. So a client that keeps
asking for tiles that are not at hand slows down the others that need such tiles,
and more of its connections slow them down more.

The model of a session stays in memory until the first request after the session
has expired.

`Server::stop` accepts no more, ends the requests that wait, gives responses the
time above and then cuts them off. A response that needs the packets of another
tile, and does not find them at hand, ends with reason 7 before that. It returns
when every thread has ended, and one that is in the middle of finding the packets
of a tile finishes that first.

There is one exception. If the address has left the machine, some systems other than
Linux do not let the server wake its own thread that waits for connections. It tries
for 5 seconds, ends everything else and leaves that thread.

## The client

`Client::new` takes the URL of one image and `ClientOptions`, which choose between
the two forms of stream. `Client::fetch` asks for a window, waits until the
response ends, and keeps what came. It blocks, and no thread stays behind.

### Windows and pictures

The caller gives the window as a `Query` with the fields that say what to send. The
client refuses those that are its own work: the target, `tid`, channels, `qid`,
`type`, `wait`, `twait`, `handled` and everything that states a cache. `stream` is
refused too.

`Fetched` has the server's reply, which says where the window served is another
than the one asked for, why the response ended, and how many bytes came. A server
may end a response before the window is complete. The same call then goes on from
there. With `len` the caller chooses how large a step is.

Not every window can be completed. This project's server, for one, forgets data-bins
that its [model of a session](#limits-of-the-server) has no room for, and sends them
again. So `fetch` ends with `ClientError::Stalled` when a response ends early and
brings no data, or when as much has come again as the client holds and nothing new
was in it. When a server gives no identifier that holds beyond a session, the client
starts from nothing each time that one ends. It then remembers the most that it held
for the window, and only what goes beyond that is new. A loop that calls `fetch`
until the window is complete therefore ends, unless it asks with a `len` of 0, which
brings no data and completes nothing. What has come is kept, and smaller windows may
still be complete.

The error has the reason that the last response gave. Reason 7, a limit of the
response, may also mean that the server was busy and out of time, so another try
later can help. Reason 255 may stand for a fault that passes.

A client that knows nothing of an image can use `Query::default()` to request
the headers without image data (C.4.2, page 45 and C.5.1, page 54). Check
`Client::image_size` even after the server reports that the window is complete.
It returns `None` if the cache still lacks a readable image area. For example,
an [EOR with reason 2 alone](../crates/emuella-jpip-http/tests/hostile_server.rs)
leaves a new client without a size. A caller that
already knows the frame size can set `Query::fsiz` on the first request and
[fetch the window directly](../crates/emuella-jpip-http/examples/qualify.rs).

`Client::image_area` tells where the image is on its reference grid. The frame of a
resolution runs from the start to the end of that area, each divided by the power of
two and rounded up, and that is not always the size divided.

`Client::picture` makes a file or codestream of what has come, as
[reconstruction](#reconstruction) describes, or names the data-bin that must come
first. `Client::codestream` makes the codestream alone, also of a file. Every call
does all of that work again, so it is not done when data arrives but when the caller
asks for it. The limits on it are lower than those of the
codec.

### Sessions and lost connections

The first request asks for a session over HTTP (C.3.3, pages 40 and 41), in which
the server knows what the client holds. When a connection is lost, or a response
cannot be read, the client cannot know whether the server took it back or counts
it as sent. So it gives up the channel, opens another, closes the old one in the
same request, and says with `model` what it holds. What had arrived is kept, with
the bytes of a message that broke off, and is not sent again. The same follows when
the server says that the session is over. It may say so once more of the channel to
close.

A server that has too many connections answers 503, or the connection is lost before
that is read. The first is `ClientError::Status` and is not tried again without a
channel. The second is like any lost connection, and ends as `ClientError::Io` when
it goes on.

The retry limit counts failed connections. It allows an extra attempt if the server
refuses a request because the channel to close has already gone. Other refusals or
broken rules end the call when another request would get the same answer.

`Fetched::attempts` counts complete HTTP requests written during the call, including
that extra attempt. It excludes failures to connect or finish a write. A successful
write cannot guarantee delivery. `Fetched::bytes` counts every
response byte read, including HTTP headers, framing and partial replies on lost
connections. `Client::requests_sent` and `Client::bytes_received` give totals across
all fetches, including those that stalled or failed. Both survive `forget` and
saturate at the maximum of `u64`.

A server that gives no channel, or one that the client cannot use, is told with each
request what the client holds. A query over 4 KiB goes in the body of a POST. One
over 60 KiB, or with more than 4,096 data-bins, leaves some of them out, headers
last, and those are sent again.

`Client::close` ends the session, for which it waits no longer than for a
connection. A client that is dropped says nothing, and the server ends its session
after a time. So it does with a session that the client gave up after a lost
connection and had no chance to name again.

### When the image changes

The client binds what it holds to the server's `tid`. A response with another `tid`
is not read. The call returns `ClientError::Changed`, everything held is dropped,
and the next call is for the new image. A server that gives `0`, or no `tid`, makes
no promise beyond a session (C.2.4, page 40), so with such a server a new session
starts from nothing. Without sessions every request does, and only a window that fits
in one response can be completed.

### Safety

There is no encryption, and no check that a server is the one that was meant. The
client connects to the host in its URL and to no other. A redirect is an error with
its status, and a channel on another host, port or transport is not used. It
follows a channel to another path on the same host and port.

A response whose length could be read in two ways is refused. So is one that ends
without a reason, or contradicts what is held, and one that has bytes after its last
message, except where only the end of the connection would show them.

`ClientLimits` has these limits, with these defaults:

| Quantity | Default |
|---|---|
| Time for a connection to one address, and for more of a response to come | 10 s and 30 s |
| Time for one call of `fetch`, with every attempt | 5 minutes |
| Attempts, and the pause between them | 3 and 0.2 s |
| Bytes of status lines and headers, number of headers, entries of a list | 32 KiB, 100 and 4,096 |
| Bytes of a response, with headers and framing | 256 MiB |
| Bytes held, and bytes of one data-bin or message | 128 MiB each |
| Data-bins held, and separate runs of bytes of each | 65,536 and 16 |
| Bytes of a picture's codestream or file | 128 MiB |
| Packets of a picture, and bytes of packet state for them | 4,194,304 and 1 GiB |
| Boxes read for a picture | 4,096 |

`Client::finish_by` sets a time at which every call of `fetch` or `close` ends, so
that several have one limit together. A server that sends a little at a time could
otherwise make each of them take as long as it may.

`Client::stop_with` gives the client a flag that another thread may set. A call that
waits for a server's answer then ends within about a twentieth of a second, with
`ClientError::Stopped`, and what had come is kept. On Windows the sending of a
request goes on until it is done or the time of the call is up.

Finding the address of a host is the system's work, and the client cannot limit its
time. When the cache is full, `fetch` ends with an error and drops nothing.
`Client::forget` empties it. A data-bin that is too long, or in too many separate
runs, is an error of its own, `Limit` or `Message`, since an empty cache would not
change that. The memory behind a data-bin that came in several messages may be up to
twice its bytes.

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
| Headers, markers and tile-parts of an indexed codestream, and boxes of its file at every depth, with the compatible brands of its File Type box | `SourceFileLimits` | Caller |
| Packets of a tile | 4,194,304, as in the decoder | Fixed |
| Bytes of a rebuilt codestream or file, and bytes copied to make its boxes | `DataBinRebuildLimits`: 256 MiB | Caller |
| Packets of a rebuilt codestream, held or not | `DataBinRebuildLimits`: 2^25 | Caller |
| Bytes of packet state set up for all tiles of it, one tile at a time | `DataBinRebuildLimits`: 8 GiB | Caller |
| Headers, markers and tile-parts of it | `DataBinRebuildLimits::codestream` | Caller |
| Boxes read for a rebuilt file, each time that one is read | `DataBinRebuildLimits`: 65,536 | Caller |
| Depth of boxes in boxes of a rebuilt file | 32 | Fixed |
| Resolutions of tile-components in the plan of one window | `WindowPlan::MAX_RUNS`: 1,048,576 | Fixed |

The limit on boxes of an indexed file holds for two counts, each alone: the boxes at
every depth, and those at the top level and directly in the JP2 Header box together
with the compatible brands of the File Type box.

Numbers are unsigned and of at most 64 bits. A larger one is refused, and is
never cut short.

The server over HTTP adds [limits of its own](#limits-of-the-server), and so does
[the client](#safety).

Names of channels are the only thing that keeps one client out of another's session,
so a server must choose them so that they cannot be guessed. `emuella-jpip` checks
their syntax and that they are not in use, and makes none. Those of
`emuella-jpip-http` have 128 random bits from the `/dev/urandom` of the system.
Where there is none, as on Windows, they are keyed hashes with the random keys that
the standard library gives its hash maps, which it does not promise to be fit for
this.

## Readings chosen

Where the text leaves something open, or could be read in two ways:

- **First `qid`.** When the request that opens a channel has no `qid`, the first
  one on the channel that has may be 1 or 2, since the opening request may or may
  not count as the first (C.3.5, page 41). When both wait, 1 goes first. When 2
  is refused before 1 arrives, its turn has passed, and 1 is then refused as
  already passed.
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
  said. Whether to follow it to another host is for the client to decide, and that of
  `emuella-jpip-http` does not.
- **A response without `JPIP-tid`.** The client takes it to be about the image that
  it asked for. When it has asked with `tid=0` it takes the identifier to be `0`.
- **A lost connection in a session.** The text does not say what a server then
  believes of the client's cache. The client says what it holds in a new session.
- **Markers that a precinct or a tile header may have.** SOD may be in a tile
  header data-bin or not (A.3.3, pages 27 and 28), and here it is not. Marker segments
  that describe tile-parts, such as TLM, PLM and PLT, stay as the codestream has
  them, and are of no use to a client that has precincts.
- **Packets without a byte.** With packed packet headers a packet may have no
  bytes in its tile-part. It counts as complete in its precinct as soon as the
  layer before it is, and in its tile as soon as everything before it is there.
- **A window smaller than the lowest resolution.** A tile-component with fewer
  decomposition levels than the window discards serves with its lowest
  resolution, and the region is widened to whole samples of that.
- **Components that a transform joins.** `comps` counts components as they are
  before the inverse component transform (C.4.8, page 47), so a request for one
  of them asks for that one alone. The plan takes the others that the transform
  joins to it as well. That is more than was asked for, and without it a client
  could show no component of the picture.
- **The JP2 Header box** is sent whole with every window, though the text lets a
  server leave out most of a second Colour Specification box.
- **A request for the codestream's box** is answered with its placeholder, as its
  contents are in the other data-bins.
- **A box that should hold boxes** and does not is one piece, in which no box is
  found.
- **Packed packet headers of several tiles.** The text puts PPM in the main header
  data-bin and SOT in none. Which headers are of which tile then follows only from
  TLM, which gives the tile of each tile-part. Without TLM, a codestream of several
  tiles with PPM is refused as not supported in reconstruction, though a server can
  serve it.
- **An SOP marker segment** that COD allows and a packet does not have is no fault
  (ISO/IEC 15444-1 A.8.1). One that is there must have the packet's number, except
  in a precinct data-bin, where nothing tells what the number should be.
- **A placeholder that offers both** a metadata-bin and a codestream for a box, as
  A.3.6.3 allows, is taken to stand for the codestream.
- **Components sent for others.** `JPIP-comps` lists the components of the request
  that exist, when some do not (D.2.11), and is not sent when none does. It does not
  name those that come with them because a transform joins them, as the client asked
  for none of these.
- **A window without a frame size** gets the main header and the boxes that every
  window needs, as C.4.2 (page 45) gives it no part of the image.
- **Preferences that are met.** The server does not make a window smaller to suit
  itself, so any preference about windows is met, and so is any on data that a
  window does not need, since none is sent. Placeholders are those of metadata-bins.
  The rest cannot be met.
- **The end of a window** has reason 2 even when the window is the whole image,
  since the server does not look at whether more could be asked for.
- **A placeholder in another box** is refused, unless the contents of that box are
  a metadata-bin. A.3.6.2 (page 30) forbids it.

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

The tests of the data-bins were written from the text too:

- a codestream of two tiles written by hand, with every data-bin, auxiliary value
  and boundary worked out from its packet headers, and files put together box by
  box with their placeholders;
- codestreams of every progression order, with packed and other packet headers,
  several tile-parts, HTJ2K and Part 2 sub-bands, in which each byte must be in
  exactly one data-bin or be one of the markers that none has;
- the same for codestreams of the general encoder with point transforms, DC
  offsets, a deadzone and a trellis of Part 2, with component stages, with
  decompositions and with kernels;
- lengths of packets against those that a PLT marker segment gives;
- windows decoded again after the body of every packet that their plan leaves out
  was overwritten, which must not change a sample;
- damage at every byte of small codestreams, and every truncation of them.

The tests of reconstruction take the decoder's own answer for the original as the
expected picture:

- a full cache of each of the codestreams above, in both forms of stream, gives
  the original samples;
- a cache with fewer layers, fewer resolutions, one component or what one window
  needs gives what the decoder gives for that part of the original;
- a cache with any other packets gives, byte by byte, the codestream put together
  from those packets and empty ones;
- a cut after every byte of a tile data-bin gives the codestream put together in the
  same way, and one after bytes all over the others gives a codestream that the
  decoder reads, or the main header is waited for;
- data-bins worked by hand give a codestream worked by hand, and damage to them is
  refused;
- a file goes through the messages of `emuella-jpip` a few hundred bytes at a time,
  and is decoded after each response until it is the original.

The tests of the server use a small client over connections on the loopback
interface:

- an image that is fetched whole, or a few hundred bytes at a time in a session,
  in both forms, decodes to the samples of the original, and a window to those of
  its region;
- the response headers, statuses and refusals, and requests of a channel that arrive
  out of order over several connections;
- malformed and slow requests, clients that take nothing in, sources that fail, and
  the limits. Those of a session are tested with `emuella-jpip`;
- random changes to a request, after which the server still answers;
- a stop while clients are idle, are half-way through a request, wait or do not
  read, and while the packets of many tiles are looked up;
- a time limit that comes when a request has already closed a channel.

The tests of the client use that server, a relay on the loopback interface that
breaks connections, and servers with a script:

- a region of a large image, a few thousand bytes at a time, over connections that
  break: there is a picture at each step after the headers, the last has the samples
  of the original in the region, and all that came, with headers and framing, is
  less than an eighth of the size of the file;
- a connection that breaks at bytes all over a response, after which nothing that
  came is sent again but headers;
- sessions that expire, idle connections that are closed, servers without sessions,
  an image that changes, channels at other places, windows that never complete, and
  sessions without an identifier that end again and again;
- responses in every framing that are right, and in many that are not, servers that
  stop or send a byte now and then, and the limits on what they send;
- a sound response with one bit changed, at places all over it, which gives a
  picture or an error.

The tests of `serve` and `fetch` run the two programs against each other on the
loopback interface:

- pictures of a whole image and of regions, sizes, layers and components of it, in
  both forms of stream, against those that `decode` writes of the original, for
  tiles and components that are not aligned with each other or the origin; and the
  same pictures again from the file that `--save` writes;
- names that a request has no right to, and directories with links, hidden files and
  files that cannot be served;
- each signal, the end of standard input, a server that sends a byte at a time, and
  the refusals of both commands;
- servers that break off after so many bytes or are something else, a file that
  changes while it is served, a disk that is full, and one interrupt or two in the
  middle of writing, after which no file is new or changed.

The fuzz workspace of the codestream crate has a target for each side, and
`scripts/soak-jpip-server.sh` runs the server among many clients for as long as it
is told. A run of two seconds is one of the tests:

| Fuzz target | What it does |
|---|---|
| `jpip_request` | Reads requests and response headers, writes them again and works out their windows |
| `jpip_sessions` | Gives requests on many channels to the sessions, in any order, and checks their limits |
| `jpip_stream` | Reads messages in pieces, against the same messages read at once, and keeps them in a cache |
| `jpip_data_bins` | Damages an image, indexes it, plans windows of it, and rebuilds it from the data-bins planned |
| `jpip_rebuild` | Rebuilds images from data-bins with gaps and damage, metadata-bins among them |
| `jpip_http` | Reads the heads of requests and responses, in pieces and at once |
| `jpip_server` | Sends whole connections to a server |
| `jpip_client` | Answers a client with anything, over connections that break |

- In the soak run, clients that keep to the rules compare every window that they get
  with the image. The server has low limits, so that they are reached. First they
  are alone, then next to a client that keeps asking for tiles that are not at hand,
  and then next to many of every kind that does harm: noise, slow requests,
  responses that are not read, sessions that are left, connections that break off or
  say nothing, costly statements and crowds on one channel.
- Afterwards the server must serve as before and stop in time, and leave no thread
  or open file. In a run of some minutes, the memory of the process must stay within
  64 MiB of what it was after the first. These are looked at only where the system
  has `/proc`.

The [optional CADI comparisons](jpip-qualification.md) exercise the client and
server separately, including cases in which a successful HTTP response does
not yield the requested picture.
