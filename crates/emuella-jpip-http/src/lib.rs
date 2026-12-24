//! A JPIP server (ISO/IEC 15444-9) over HTTP/1.1, on the standard library
//! alone. Plain HTTP, without encryption or authentication.
//!
//! ```
//! use emuella_j2k::{
//!     GeneralEncodeComponent, GeneralEncodeImage, GeneralEncodeOptions, encode_general,
//! };
//! use emuella_jpip_http::{Catalogue, Server, ServerOptions};
//! use std::io::{Read, Write};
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
//! let mut client = std::net::TcpStream::connect(server.address())?;
//! client.write_all(b"GET /small?fsiz=2,2 HTTP/1.0\r\n\r\n")?;
//! let mut response = Vec::new();
//! client.read_to_end(&mut response)?;
//! assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));
//! server.stop();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
mod answer;
mod catalogue;
mod http;
mod limits;
mod names;
mod plan;
mod server;
mod store;
mod view;

pub use catalogue::*;
pub use limits::*;
pub use server::*;
