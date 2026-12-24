# emuella-jpip-http

A JPIP (ISO/IEC 15444-9) server for JPEG 2000 images over plain HTTP/1.1, on the
Rust standard library alone. It joins the protocol of `emuella-jpip` to the codec
of `emuella-j2k`, and adds sockets, threads, time limits and names for channels.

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
- **Everything that a client can ask for has a limit**, in `ServerLimits`.
- **It stops when it is dropped**, and leaves no thread or connection behind.

[`docs/jpip.md`](../../docs/jpip.md#the-server) describes the server, its limits
and the readings chosen. It is implemented from the text and self-checked: no
other JPIP client has been tried against it. The package is not published.
