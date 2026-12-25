//! The limits of the client and the server by name, as keyword arguments give
//! them and dictionaries show them.

use std::time::Duration;

use emuella_j2k_core::SourceFileLimits;
use emuella_jpip_http::{ClientLimits, ServerLimits};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::general::invalid;

/// One limit, in the place that the crate has for it.
pub(super) enum Place<'a> {
    Size(&'a mut usize),
    Count(&'a mut u32),
    Long(&'a mut u64),
    /// A time that must be more than nothing, or the wait for anything fails.
    Time(&'a mut Duration),
    /// One that may be nothing.
    Pause(&'a mut Duration),
    /// A time in thousandths of a second.
    Millis(&'a mut u64),
}

/// The time that a number of seconds stands for.
pub(super) fn seconds(name: &str, value: f64) -> PyResult<Duration> {
    /// More than 30 years. The clocks of some systems do not go much further.
    const MOST: f64 = 1e9;
    let time = Duration::try_from_secs_f64(value).ok();
    time.filter(|time| value <= MOST && !time.is_zero())
        .ok_or_else(|| {
            invalid(&format!(
                "{name} must be a number of seconds above 0 and up to 1e9"
            ))
        })
}

impl Place<'_> {
    fn set(self, name: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        match self {
            Self::Size(place) => *place = value.extract()?,
            Self::Count(place) => *place = value.extract()?,
            Self::Long(place) => *place = value.extract()?,
            Self::Time(place) => *place = seconds(name, value.extract()?)?,
            Self::Pause(place) => {
                let value = value.extract()?;
                *place = if value == 0.0 {
                    Duration::ZERO
                } else {
                    seconds(name, value)?
                };
            }
            Self::Millis(place) => {
                let time = seconds(name, value.extract()?)?.as_millis();
                // At most 1e12, and a part of a thousandth still is a time.
                *place = u64::try_from(time).unwrap_or(u64::MAX).max(1);
            }
        }
        Ok(())
    }

    fn put(self, name: &str, dict: &Bound<'_, PyDict>) -> PyResult<()> {
        match self {
            Self::Size(place) => dict.set_item(name, *place),
            Self::Count(place) => dict.set_item(name, *place),
            Self::Long(place) => dict.set_item(name, *place),
            Self::Time(place) | Self::Pause(place) => dict.set_item(name, place.as_secs_f64()),
            Self::Millis(place) => dict.set_item(name, Duration::from_millis(*place).as_secs_f64()),
        }
    }
}

/// Take the limits that the caller names.
pub(super) fn set<'a>(
    places: impl IntoIterator<Item = (&'static str, Place<'a>)>,
    given: Option<&Bound<'_, PyDict>>,
) -> PyResult<()> {
    let Some(given) = given else {
        return Ok(());
    };
    let left = given.copy()?;
    for (name, place) in places {
        if let Some(value) = left.get_item(name)? {
            place.set(name, &value)?;
            left.del_item(name)?;
        }
    }
    match left.keys().iter().next() {
        Some(name) => Err(PyTypeError::new_err(format!("there is no limit {name}"))),
        None => Ok(()),
    }
}

/// Every limit with its number, times in seconds.
pub(super) fn dict<'a, 'py>(
    py: Python<'py>,
    places: impl IntoIterator<Item = (&'static str, Place<'a>)>,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (name, place) in places {
        place.put(name, &dict)?;
    }
    Ok(dict)
}

pub(super) fn client(limits: &mut ClientLimits) -> [(&'static str, Place<'_>); 20] {
    let ClientLimits { cache, rebuild, .. } = limits;
    [
        ("connect_time", Place::Time(&mut limits.connect_time)),
        ("read_time", Place::Time(&mut limits.read_time)),
        ("fetch_time", Place::Time(&mut limits.fetch_time)),
        ("attempts", Place::Count(&mut limits.attempts)),
        ("pause", Place::Pause(&mut limits.pause)),
        ("head_bytes", Place::Size(&mut limits.head_bytes)),
        ("headers", Place::Size(&mut limits.headers)),
        ("entries", Place::Size(&mut limits.entries)),
        ("response_bytes", Place::Long(&mut limits.response_bytes)),
        ("cache_bytes", Place::Size(&mut cache.bytes)),
        ("cache_bins", Place::Size(&mut cache.bins)),
        ("cache_ranges", Place::Size(&mut cache.ranges_per_bin)),
        ("bin_bytes", Place::Long(&mut cache.max_bin_length)),
        ("image_bytes", Place::Long(&mut rebuild.max_bytes)),
        ("image_packets", Place::Long(&mut rebuild.max_packets)),
        (
            "image_packet_state",
            Place::Long(&mut rebuild.max_packet_state),
        ),
        ("image_boxes", Place::Size(&mut rebuild.max_boxes)),
        (
            "image_header_bytes",
            Place::Size(&mut rebuild.codestream.header_bytes),
        ),
        (
            "image_markers",
            Place::Size(&mut rebuild.codestream.markers),
        ),
        (
            "image_tile_parts",
            Place::Size(&mut rebuild.codestream.tile_parts),
        ),
    ]
}

pub(super) fn server<'a>(
    limits: &'a mut ServerLimits,
    images: &'a mut SourceFileLimits,
) -> [(&'static str, Place<'a>); 30] {
    let ServerLimits {
        query, sessions, ..
    } = limits;
    [
        ("connections", Place::Size(&mut limits.connections)),
        ("requests", Place::Size(&mut limits.requests)),
        ("head_bytes", Place::Size(&mut limits.head_bytes)),
        ("headers", Place::Size(&mut limits.headers)),
        ("body_bytes", Place::Size(&mut limits.body_bytes)),
        ("idle_time", Place::Time(&mut limits.idle_time)),
        ("request_time", Place::Time(&mut limits.request_time)),
        ("queue_time", Place::Time(&mut limits.queue_time)),
        ("write_time", Place::Time(&mut limits.write_time)),
        ("response_time", Place::Time(&mut limits.response_time)),
        ("stop_time", Place::Pause(&mut limits.stop_time)),
        ("query_bytes", Place::Size(&mut query.bytes)),
        ("query_entries", Place::Size(&mut query.entries)),
        ("sessions", Place::Size(&mut sessions.sessions)),
        ("session_channels", Place::Size(&mut sessions.channels)),
        ("session_waiting", Place::Size(&mut sessions.waiting)),
        ("session_bins", Place::Size(&mut sessions.bins)),
        (
            "session_capabilities",
            Place::Size(&mut sessions.capabilities),
        ),
        ("session_idle_time", Place::Millis(&mut sessions.idle)),
        ("session_time", Place::Millis(&mut sessions.lifetime)),
        ("message_bytes", Place::Long(&mut limits.message_bytes)),
        ("response_bytes", Place::Long(&mut limits.response_bytes)),
        ("response_steps", Place::Long(&mut limits.response_steps)),
        ("index_bytes", Place::Size(&mut limits.index_bytes)),
        ("indexing", Place::Size(&mut limits.indexing)),
        ("image_boxes", Place::Size(&mut images.boxes.max_boxes)),
        ("image_box_bytes", Place::Long(&mut images.boxes.max_bytes)),
        (
            "image_header_bytes",
            Place::Size(&mut images.codestream.header_bytes),
        ),
        ("image_markers", Place::Size(&mut images.codestream.markers)),
        (
            "image_tile_parts",
            Place::Size(&mut images.codestream.tile_parts),
        ),
    ]
}
