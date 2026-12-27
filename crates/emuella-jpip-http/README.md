# emuella-jpip-http

A JPIP (ISO/IEC 15444-9) server and client for JPEG 2000 images over plain
HTTP/1.1, on the Rust standard library alone. They join the protocol of
`emuella-jpip` to the codec of `emuella-j2k`, and add sockets, threads, time limits
and names for channels.

The documented client and server are a supported public Rust API for
0.1.x. Applications can rely on compatible updates within that series.
The `test-support` feature is for fuzzing and carries no such guarantee.
For a different transport, use `emuella-jpip` directly.

## The server

```rust,ignore
let mut catalogue = Catalogue::new();
catalogue.add("maps/harbour", "harbour.v7", source)?;
let server = Server::start(catalogue, ServerOptions::default())?;
println!("http://{}/maps/harbour", server.address());
```

- **It serves what the catalogue has.** The caller gives each image a name, an
  identifier that changes with its contents, and a `CodestreamSource` to read it
  from. A request can name an image of the catalogue, and nothing else.
- **It listens on the local machine** unless told otherwise. It has no encryption
  and does not ask who a client is. To serve others, put a reverse proxy in front
  of it that does both.
- **Everything that a client can ask for has a limit**, nearly always one in
  `ServerLimits`.
- **It stops when it is dropped**, and leaves no thread or connection behind. If
  its address has left the machine, some systems other than Linux let one thread
  stay.

## The client

```rust,ignore
let mut client = Client::new("http://localhost:8080/maps/harbour", ClientOptions::default())?;
let mut window = Query::default();
window.fsiz = Some(FrameSize { size: [2048, 1536], round: Round::Down });
window.roff = Some([700, 300]);
window.rsiz = Some([640, 400]);
window.len = Some(20_000);
loop {
    let fetched = client.fetch(&window)?;
    if let DataBinRebuild::Rebuilt(image) = client.picture()? {
        show(&image.bytes);
    }
    if fetched.is_complete() {
        break;
    }
}
client.close();
```

- **It gets what the window needs**, in as many steps as the caller likes, and
  makes a file or codestream of what has come after any of them.
- **It goes on after a lost connection** from what it holds. What came is not sent
  again by a server whose identifiers last, as this one's do, unless it is too
  much to list in a request.
- **It trusts no server.** What one can make it keep, wait for and work on has a
  limit, in `ClientLimits`. `finish_by` limits several calls together, and
  `stop_with` takes a flag by which another thread ends them.
  It goes to no other host for a server.
- **It blocks**, and sends one request at a time.

[`docs/jpip.md`](../../docs/jpip.md#the-server) describes the server and the
client, their limits and the readings chosen. The
[independent comparisons](../../docs/jpip-qualification.md) describe which
requests worked with CADI 3.1 and which failed. The package is not published.
