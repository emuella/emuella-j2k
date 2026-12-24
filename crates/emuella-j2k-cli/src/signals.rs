//! The signals that ask a program to stop.
#![cfg_attr(unix, allow(unsafe_code))]

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

/// The signal that came, or 0.
static CAUGHT: AtomicI32 = AtomicI32::new(0);
/// How many more signals are only noted.
static PATIENCE: AtomicU32 = AtomicU32::new(0);

/// From now on `patience` signals to interrupt, end or hang up are only noted,
/// so that the program can stop in good order. Then the same signal ends it at
/// once.
///
/// A signal that the program was started to ignore, as `nohup` does, stays
/// ignored. Other systems than Unix end the program as before.
pub(crate) fn note(patience: u32) {
    PATIENCE.store(patience, Ordering::SeqCst);
    #[cfg(unix)]
    unix::note();
}

/// The name of the signal that has come.
pub(crate) fn caught() -> Option<&'static str> {
    match CAUGHT.load(Ordering::SeqCst) {
        0 => None,
        1 => Some("SIGHUP"),
        2 => Some("SIGINT"),
        _ => Some("SIGTERM"),
    }
}

#[cfg(unix)]
mod unix {
    use super::{CAUGHT, PATIENCE};
    use std::ffi::c_int;
    use std::sync::atomic::Ordering;

    // The numbers that every Unix gives these signals, and the values that it
    // gives the two actions that are not functions.
    const SIGNALS: [c_int; 3] = [1, 2, 15];
    const DEFAULT: usize = 0;
    const IGNORE: usize = 1;

    unsafe extern "C" {
        /// `signal` of the C library, with its pointers to functions as numbers.
        fn signal(number: c_int, action: usize) -> usize;
    }

    extern "C" fn handler(number: c_int) {
        CAUGHT.store(number, Ordering::SeqCst);
        let left = PATIENCE.load(Ordering::SeqCst).saturating_sub(1);
        PATIENCE.store(left, Ordering::SeqCst);
        if left == 0 {
            // SAFETY: `signal` may be called from a handler, and the number is
            // that of the signal being handled.
            unsafe { signal(number, DEFAULT) };
        }
    }

    pub(super) fn note() {
        for number in SIGNALS {
            // SAFETY: The numbers are those of signals, IGNORE is an action, and
            // `handler` has the type that an action must have. All that it does
            // is allowed in a handler: loads and stores of lock-free atomics,
            // and `signal`.
            unsafe {
                if signal(number, IGNORE) != IGNORE {
                    signal(number, handler as *const () as usize);
                }
            }
        }
    }
}
