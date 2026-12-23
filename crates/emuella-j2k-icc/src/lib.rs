//! Bounded ICC profile parsing and evaluation, from device values through the
//! profile connection space (PCS) to XYZ, linear sRGB or sRGB.
//!
//! The authority for a version 4 profile is ICC.1:2010 (profile version 4.3),
//! and ICC.1:2022 for parametric function type 4 and negative matrix columns
//! only. For a version 2 profile it is ICC.1:2001-04 (profile version 2.4).
//! Clause references name ICC.1:2010 unless they say otherwise.
//! [`Profile::parse`] validates the header and tag table of a profile without
//! allocating. [`Profile::transform`] then chooses the
//! profile's model for a [`RenderingIntent`], and the [`Transform`] evaluates
//! device values to a [`PcsColour`], which converts to D50 XYZ, linear sRGB or
//! sRGB. The parts are also available alone: [`Profile::grey_model`] and
//! [`Profile::matrix_model`] build the computational models of Annex F, and
//! [`Lut::parse`] reads one lookup-table element, which gives encoded PCS
//! values. The package README states the design, the checks and what is
//! refused.
//!
//! [`Profile::transform_with_black_point_compensation`] also maps the profile's
//! black point to the black of these outputs, by ISO 18619:2015. No other
//! transform does so.
//!
//! The crate is `no_std` with `alloc`, has no dependencies and evaluates with
//! its own arithmetic, so its results do not depend on the platform.
//!
//! ```
//! use emuella_j2k_icc::Curve;
//!
//! // A curveType element with two entries, 0 and 65535: a straight line.
//! let element = b"curv\0\0\0\0\0\0\0\x02\0\0\xff\xff";
//! let curve = Curve::parse(element)?;
//! assert_eq!(curve.evaluate(0.25), 0.25);
//! # Ok::<(), emuella_j2k_icc::Error>(())
//! ```
#![no_std]
extern crate alloc;

mod black_point;
mod curve;
mod element;
mod error;
mod header;
mod lut;
#[doc(hidden)]
pub mod math;
mod model;
mod output;
mod profile;
mod to_device;
mod transform;

pub use curve::Curve;
pub use error::{Error, Signature, UnsupportedFeature};
pub use header::{ColourSpace, DeviceClass, Header, Pcs, RenderingIntent, Version};
pub use lut::{Lut, LutType};
pub use model::{GreyModel, MatrixModel, PcsColour};
pub use profile::Profile;
pub use transform::Transform;
