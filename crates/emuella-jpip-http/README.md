# emuella-jpip-http

A JPIP (ISO/IEC 15444-9) server and client for JPEG 2000 images over plain
HTTP/1.1, on the Rust standard library alone. They join the protocol of
`emuella-jpip` to the codec of `emuella-j2k`, and add sockets, threads, time limits
and names for channels.

The documented client and server are a supported public Rust API for
0.1.x. Applications can rely on compatible updates within that series.
The `test-support` feature is for fuzzing and carries no such guarantee.
For a different transport, use `emuella-jpip` directly.

## Serve and fetch an image

Use Rust 1.97.1 or later. Run `cargo new local-picture`, then
`cd local-picture`. To use the 0.1.0 crates from crates.io, add the
following entries under `[dependencies]` in `Cargo.toml`. The example
uses all three APIs directly.

```toml
emuella-j2k = "=0.1.0"
emuella-jpip = "=0.1.0"
emuella-jpip-http = "=0.1.0"
```

Replace `src/main.rs` with this program and run `cargo run`. It encodes
four samples in memory, serves the image on a local port, fetches it
and checks every decoded sample. A successful run exits silently.

```rust
use emuella_j2k::{
    CodestreamSource, ComponentLayout, DataBinRebuild, DecodeOptions,
    GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions,
    ImageData, SliceSource, SourceError, decode, encode_general,
};
use emuella_jpip::{FrameSize, Query, Round};
use emuella_jpip_http::{Catalogue, Client, ClientOptions, Server, ServerOptions};

struct ImageBytes(Vec<u8>);

impl CodestreamSource for ImageBytes {
    fn len(&self) -> Result<u64, SourceError> {
        Ok(self.0.len() as u64)
    }

    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> Result<(), SourceError> {
        SliceSource::new(&self.0).read_exact_at(offset, out)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let components = [GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2)];
    let image = GeneralEncodeImage::new(2, 2, &components);
    let bytes = encode_general(&image, &GeneralEncodeOptions::default())?;
    let mut catalogue = Catalogue::new();
    catalogue.add("small", "small-1", ImageBytes(bytes))?;
    let server = Server::start(catalogue, ServerOptions::default())?;

    let url = format!("http://{}/small", server.address());
    let mut client = Client::new(&url, ClientOptions::default())?;
    let mut window = Query::default();
    window.fsiz = Some(FrameSize { size: [2, 2], round: Round::Down });
    assert!(client.fetch(&window)?.is_complete());
    let DataBinRebuild::Rebuilt(picture) = client.picture()? else {
        return Err("missing image data".into());
    };
    let options = DecodeOptions::default().with_target_layout(ComponentLayout::Interleaved);
    let decoded = decode(&picture.bytes, &options)?;
    assert_eq!(decoded.data, ImageData::Interleaved(vec![1, 2, 3, 4]));
    client.close();
    server.stop();
    Ok(())
}
```

## The server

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

- For larger images, set `roff` and `rsiz` within the requested frame
  and `len` to bound the response. Several fetches may be needed. A complete
  response can still lack the data needed to reconstruct the picture.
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

[The JPIP guide](https://github.com/emuella/emuella-j2k/blob/main/docs/jpip.md#the-server)
describes the server and the client, their limits and the readings chosen.
The [independent comparisons](https://github.com/emuella/emuella-j2k/blob/main/docs/jpip-qualification.md)
describe which requests worked with CADI 3.1 and which failed.
