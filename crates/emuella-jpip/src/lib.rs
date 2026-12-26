//! The messages, requests, sessions and cache models of JPIP, without any
//! transport or codec.
//!
//! [`Query`] and [`Reply`] are the request fields and response headers.
//! [`Sessions`] keeps channels and their queues, and [`ServerModel`] what a
//! client holds. [`Responder`] makes the messages of a JPP- or JPT-stream, and
//! [`Decoder`] with [`Cache`] take them in. `docs/jpip.md` describes the whole.
//!
//! [`Request`], [`ResponseFields`] and [`deliver`] are an older and narrower
//! interface for requests without a session; the package README gives its
//! boundaries.
//!
//! # Select a window without a transport
//!
//! A query without a frame size requests no image window. For a region,
//! supply the frame size, then an offset and size relative to that frame.
//! The area comes from the codestream and may start away from the origin.
//!
//! ```
//! use emuella_jpip::{ImageArea, Query, QueryLimits, Window};
//!
//! let area = ImageArea { start: [10, 4], end: [110, 54] };
//! assert_eq!(Window::for_query(area, &Query::default()), None);
//! let limits = QueryLimits::default();
//! let query = Query::parse("fsiz=50,25&roff=1,2&rsiz=8,6", &limits).unwrap();
//! let window = Window::for_query(area, &query).unwrap();
//! assert_eq!(window.reduce, 1);
//! assert_eq!(window.on_grid(), ([6, 4], [14, 10]));
//! assert!(Query::parse("fsiz=50,25&fsiz=100,50", &limits).is_err());
//! ```
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

mod cache;
mod client;
mod delivery;
mod framing;
mod knowledge;
mod metadata;
mod query;
mod reply;
mod request;
mod responder;
mod session;
mod statements;
mod syntax;
mod window;
pub use cache::*;
pub use client::*;
pub use delivery::*;
pub use framing::*;
pub use knowledge::*;
pub use metadata::*;
pub use query::*;
pub use reply::*;
pub use request::*;
pub use responder::*;
pub use session::*;
pub use statements::*;
pub use syntax::*;
pub use window::*;

/// Malformed input, unsupported selected-profile behaviour, or a resource limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Malformed,
    Unsupported,
    Limit,
    Truncated,
    Conflict,
    Identity,
    Source,
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "JPIP {:?}", self)
    }
}
#[cfg(feature = "std")]
impl std::error::Error for Error {}

/// Normalised JPP bin identity. Extended precinct class 1 shares class 0 storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct BinKey {
    pub class: u64,
    pub id: u64,
}
impl BinKey {
    pub fn new(class: u64, id: u64) -> Result<Self, Error> {
        match class {
            0 | 1 => Ok(Self { class: 0, id }),
            2 | 8 => Ok(Self { class, id }),
            6 if id == 0 => Ok(Self { class, id }),
            _ => Err(Error::Unsupported),
        }
    }
    /// The bin of a whole tile, which only a JPT-stream has.
    pub fn tile(tile: u64) -> Self {
        Self { class: 4, id: tile }
    }
}

/// Annex A.3.2.1 precinct identity for a single codestream.
pub fn precinct_id(
    tile: u64,
    tiles: u64,
    component: u64,
    components: u64,
    sequence: u64,
) -> Result<u64, Error> {
    if tiles == 0 || components == 0 || tile >= tiles || component >= components {
        return Err(Error::Malformed);
    }
    sequence
        .checked_mul(components)
        .and_then(|v| v.checked_add(component))
        .and_then(|v| v.checked_mul(tiles))
        .and_then(|v| v.checked_add(tile))
        .ok_or(Error::Limit)
}
