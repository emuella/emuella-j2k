//! JPIP for Python: a client for one image on a server, and a server of files
//! and bytes, both over plain HTTP.
//!
//! Every operation is that of `emuella-jpip-http`. This module owns the threads
//! on which Python waits, the typed exceptions and the translation of windows
//! and limits. It adds no protocol and no codec behaviour.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use pyo3::prelude::*;

use crate::encode::CancelFlag;
use crate::general::{CancelledError, J2kError, internal};

mod client;
mod limits;
mod server;

pyo3::create_exception!(
    emuella_j2k,
    JpipError,
    J2kError,
    "Base class of what goes wrong between a JPIP client and a server."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipConnectionError,
    JpipError,
    "There is no connection to the server, or it was lost, after every attempt."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipTimeoutError,
    JpipConnectionError,
    "The time for a connection, for the next bytes or for the whole call is over."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipProtocolError,
    JpipError,
    "The server's answer breaks the rules. The attribute `part` is where: \
     `\"http\"`, `\"header\"` for a header of JPIP, or `\"message\"`."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipStatusError,
    JpipError,
    "The server refused the request, or sends the client elsewhere. The attribute \
     `status` is the number of its answer."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipChangedError,
    JpipError,
    "The image on the server is no longer the one of which the client held data. \
     That data is gone, and the next fetch is of the new image."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipLimitError,
    JpipError,
    "The server's answer goes over a limit of the client."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipCacheFullError,
    JpipLimitError,
    "The client has no room for more data. `JpipClient.forget` empties it."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipStalledError,
    JpipError,
    "The server brings nothing new, and the window is not complete. The attribute \
     `end` is the reason that it gives."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipIncompleteError,
    JpipError,
    "Too little has come to make an image of."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipCatalogueError,
    JpipError,
    "An image cannot be served. The attribute `name` is its name, and the cause \
     is the codec's or the system's own exception, if there is one."
);
pyo3::create_exception!(
    emuella_j2k,
    JpipServerError,
    JpipError,
    "The server cannot listen on its address."
);

/// Register the classes and exceptions on the module.
pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<client::JpipClient>()?;
    module.add_class::<server::JpipServer>()?;
    for (name, exception) in [
        ("JpipError", py.get_type::<JpipError>()),
        ("JpipConnectionError", py.get_type::<JpipConnectionError>()),
        ("JpipTimeoutError", py.get_type::<JpipTimeoutError>()),
        ("JpipProtocolError", py.get_type::<JpipProtocolError>()),
        ("JpipStatusError", py.get_type::<JpipStatusError>()),
        ("JpipChangedError", py.get_type::<JpipChangedError>()),
        ("JpipLimitError", py.get_type::<JpipLimitError>()),
        ("JpipCacheFullError", py.get_type::<JpipCacheFullError>()),
        ("JpipStalledError", py.get_type::<JpipStalledError>()),
        ("JpipIncompleteError", py.get_type::<JpipIncompleteError>()),
        ("JpipCatalogueError", py.get_type::<JpipCatalogueError>()),
        ("JpipServerError", py.get_type::<JpipServerError>()),
    ] {
        module.add(name, exception)?;
    }
    Ok(())
}

/// `error` with one more attribute.
fn with_attribute<'py>(
    py: Python<'py>,
    error: PyErr,
    name: &str,
    value: impl IntoPyObject<'py>,
) -> PyErr {
    match error.value(py).setattr(name, value) {
        Ok(()) => error,
        Err(failure) => failure,
    }
}

/// What ends a wait before the work is done, besides a signal.
#[derive(Default)]
struct Patience<'a> {
    cancel: Option<&'a CancelFlag>,
    end: Option<Instant>,
}

/// Do `work` on a thread of its own, and wait for it without the interpreter's
/// lock.
///
/// Python handles signals only on its main thread, and only when that asks. So
/// this looks for them again and again, and what Ctrl+C raises ends the wait. The
/// work is then told by its flag that nobody waits for it, and ends by itself. It
/// must not touch the interpreter, which may be gone by then.
fn wait<T: Send + 'static>(
    py: Python<'_>,
    patience: &Patience<'_>,
    work: impl FnOnce(&Arc<AtomicBool>) -> T + Send + 'static,
) -> PyResult<T> {
    const LOOK: Duration = Duration::from_millis(50);
    let cancelled = || CancelledError::new_err("a `CancelFlag` ended the wait");
    if patience.cancel.is_some_and(CancelFlag::is_set) {
        return Err(cancelled());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, mut receiver) = mpsc::sync_channel(1);
    let theirs = Arc::clone(&stop);
    thread::Builder::new()
        .name("jpip".into())
        .spawn(move || {
            // If nobody waits any more, the result is dropped here.
            let _ = sender.send(work(&theirs));
        })
        .map_err(|error| internal(&format!("there is no thread for the work: {error}")))?;
    let given_up = |error| {
        stop.store(true, Ordering::SeqCst);
        Err(error)
    };
    loop {
        let left = patience.end.map_or(LOOK, |end| {
            end.saturating_duration_since(Instant::now()).min(LOOK)
        });
        let (result, back) = py.detach(move || (receiver.recv_timeout(left), receiver));
        receiver = back;
        match result {
            Ok(done) => return Ok(done),
            // The panic has been reported where it happened.
            Err(RecvTimeoutError::Disconnected) => {
                return Err(internal("the work broke off"));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if let Err(signal) = py.check_signals() {
            return given_up(signal);
        }
        if patience.cancel.is_some_and(CancelFlag::is_set) {
            return given_up(cancelled());
        }
        if patience.end.is_some_and(|end| Instant::now() >= end) {
            return given_up(JpipTimeoutError::new_err(
                "the time that the call was given is over",
            ));
        }
    }
}

/// What an earlier panic left is not used any more, so it counts as gone.
fn locked<T>(slot: &Mutex<Option<T>>) -> MutexGuard<'_, Option<T>> {
    slot.lock().unwrap_or_else(|poisoned| {
        let mut slot = poisoned.into_inner();
        *slot = None;
        slot
    })
}
