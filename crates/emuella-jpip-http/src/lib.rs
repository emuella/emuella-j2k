//! A JPIP server and client (ISO/IEC 15444-9) over HTTP/1.1, on the standard
//! library alone. Plain HTTP, without encryption or authentication.
//!
//! ```
//! use emuella_j2k::{
//!     DataBinRebuild, DecodeOptions, GeneralEncodeComponent, GeneralEncodeImage,
//!     GeneralEncodeOptions, decode, encode_general,
//! };
//! use emuella_jpip::{FrameSize, Query, Round};
//! use emuella_jpip_http::{Catalogue, Client, ClientOptions, Server, ServerOptions};
//!
//! # struct InMemory(Vec<u8>);
//! # impl emuella_j2k::CodestreamSource for InMemory {
//! #     fn len(&self) -> Result<u64, emuella_j2k::SourceError> {
//! #         Ok(self.0.len() as u64)
//! #     }
//! #     fn read_exact_at(&self, at: u64, to: &mut [u8]) -> Result<(), emuella_j2k::SourceError> {
//! #         emuella_j2k::SliceSource::new(&self.0).read_exact_at(at, to)
//! #     }
//! # }
//! let component = GeneralEncodeComponent::new(8, false, &[1, 2, 3, 4], 2);
//! let image = GeneralEncodeImage::new(2, 2, std::slice::from_ref(&component));
//! let codestream = encode_general(&image, &GeneralEncodeOptions::default())?;
//!
//! let mut catalogue = Catalogue::new();
//! // `InMemory` is a `CodestreamSource`. A file is one that reads itself.
//! catalogue.add("small", "small-1", InMemory(codestream))?;
//! let server = Server::start(catalogue, ServerOptions::default())?;
//!
//! let url = format!("http://{}/small", server.address());
//! let mut client = Client::new(&url, ClientOptions::default())?;
//! let mut window = Query::default();
//! window.fsiz = Some(FrameSize { size: [2, 2], round: Round::Down });
//! while !client.fetch(&window)?.is_complete() {}
//! let DataBinRebuild::Rebuilt(picture) = client.picture()? else {
//!     panic!("the headers have not come");
//! };
//! let picture = decode(&picture.bytes, &DecodeOptions::default())?;
//! assert_eq!(picture.info.width, 2);
//! client.close();
//! server.stop();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
mod answer;
mod catalogue;
mod client;
mod http;
mod limits;
mod names;
mod plan;
mod server;
mod store;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
mod view;
mod wire;

pub use catalogue::*;
pub use client::*;
pub use limits::*;
pub use server::*;
